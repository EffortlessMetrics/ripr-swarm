//! Finds a test that runs a changed function through other functions (#21293).
//!
//! The related-test graph follows a caller only when every step is a call it
//! can name, because a test it relates can earn credit. What it cannot follow
//! (a member of an exported object, a callback, a factory, a long chain) used
//! to end in "no test found", also for functions a whole suite runs.
//!
//! This reading walks back from the changed function over every top-level
//! declaration that names it, or names one found before, through imports and
//! re-exports, until a test file uses one. That does not show that a test
//! notices a change: the confident "no test found" becomes "cannot tell", with
//! the name of the test. What no used code names keeps `no_static_path`.
//!
//! A changed method or constructor starts from its class (#21371):
//! `Ky.create(..)`, `new Ky(..)`. A test file that calls the changed function
//! outside any test, as immer's do with `enableMapSet()`, is named too, also
//! when the call stands in a suite or in a hook before the tests (#21923). A
//! function that a suite declares is read like one of the file (#22909). A test
//! file whose tests a helper of the project declares counts too (#22955).

use super::discovery::is_test_file;
use super::offpath_mocks::{Edge, ModuleGraph, ModuleGraphInputs, import_specifiers};
use super::owners::extract_imports_for_test_file;
use super::parse::parse_on_worker;
use super::paths::normalized_path;
use super::related_tests::normalized_module_path;
use super::source_type_for;
use super::tests_extract::extract_mocks_from_statements;
use super::types::{TypeScriptOwner, TypeScriptTest};
use oxc_ast::ast::*;
use oxc_ast_visit::{Visit, walk};
use oxc_parser::Parser;
use oxc_syntax::scope::ScopeFlags;
use std::cell::{Cell, OnceCell, RefCell};
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet, VecDeque};
use std::path::{Path, PathBuf};
use std::rc::Rc;

/// Declarations followed for one changed function, and modules read for all
/// of them. Past either the finding keeps `no_static_path`.
const MAX_PLACES: usize = 4_000;
const MAX_MODULES: usize = 1_500;
/// Declarations followed for all changed functions of a run.
const MAX_WORK: usize = 200_000;

/// The test and the name it uses.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct CallerReach {
    pub(crate) caller: String,
    pub(crate) test_file: PathBuf,
    pub(crate) how: ReachedBy,
}

/// How the test file uses the changed function.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum ReachedBy {
    /// Through `caller`.
    Caller,
    /// It calls the function itself, outside any test.
    Setup,
    /// It uses the function itself, in tests that a helper of the project
    /// declares or hands `it` to, so ripr reads none of them (#22955).
    HelperTests,
}

/// What one module declares, imports and exports, by name only.
#[derive(Clone, Debug, Default)]
struct ModuleNames {
    declarations: Vec<Declared>,
    /// What is made from each name.
    links: OnceCell<BTreeMap<String, Vec<(String, bool)>>>,
    /// What the other top-level statements use: `describe(..)` in a test file.
    loose: Uses,
    /// The modules a test file mocks.
    mocks: Vec<String>,
    supplied: Supplied,
    imports: Vec<Imported>,
    /// `export { local as exported }`; a declaration's own export is here too.
    exports: Vec<(String, String)>,
    /// `export { imported as exported } from "source"`; `None` for the whole
    /// module (`export * as exported`).
    forwards: Vec<(String, Option<String>, String)>,
    /// `export * from "source"`.
    stars: Vec<String>,
    /// It assigns `module.exports`, so its default export is the object
    /// `require` returns and `{ a }` takes a member of it.
    commonjs: bool,
    /// It has an ES `export`, so `exports` is a name like any other.
    esm: bool,
    /// `exports` is still that object, as in `exports = module.exports = {}`.
    exports_kept: bool,
    /// The imports and re-exports above by the module they come from.
    from: HashMap<String, Vec<Link>>,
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

/// An entry of `imports`, `forwards` or `stars`.
#[derive(Clone, Copy, Debug)]
enum Link {
    Import(usize),
    Forward(usize),
    Star,
}

/// The links of one module's importers.
#[derive(Default)]
struct Importers {
    /// By the name they take.
    named: HashMap<String, Vec<Importer>>,
    /// Those that take the whole module, or what stands for it.
    whole: Vec<Importer>,
}

struct Importer {
    file: PathBuf,
    path: String,
    module: Rc<ModuleNames>,
    link: Link,
}

/// One top-level declaration and the names its code uses.
#[derive(Clone, Debug, Default)]
struct Declared {
    name: String,
    uses: Uses,
    /// What each named property of an object literal or member of a class uses.
    members: Vec<(String, Uses)>,
    /// Those of them that are functions, so their code runs only where
    /// something calls them; `false` for one that is another name's value,
    /// as `a` in `{ a }`.
    functions: BTreeMap<String, bool>,
    /// The class it extends, whose members it has too, except those it
    /// declares again without `super.a`.
    extends: Option<String>,
    replaced: BTreeSet<String>,
    /// A function, so its code runs only where something calls it.
    function: bool,
    /// A function that does nothing but throw.
    throws: bool,
    /// Declares a test that asserts something.
    has_tests: bool,
}

#[derive(Clone, Debug, Default)]
struct Uses {
    /// How each name is used.
    names: BTreeMap<String, Use>,
    /// Property names read or called on anything, and whether other than in a
    /// check that never calls a function.
    properties: BTreeMap<String, bool>,
    /// Names the function or block being read binds, which hide the ones
    /// around it.
    bound: BTreeSet<String>,
    /// Members read on `this`.
    this: BTreeSet<String>,
    /// Reading a `throw` statement.
    in_throw: bool,
    /// Reading a function that is handed to a call.
    handed: bool,
    /// Members by name, and the object each is taken from.
    takes: BTreeMap<String, BTreeSet<Take>>,
    /// Names, and those that the value of each is made from.
    made: Vec<(String, BTreeMap<String, bool>)>,
    /// What the pattern being read takes apart.
    source: Option<Root>,
    /// Those of `bound` that get their value from a caller or a loop.
    unknown: BTreeSet<String>,
    /// The names handed to the method call being read.
    given: Vec<String>,
    /// Names the tests spy on; `*` for one that is computed.
    spied: BTreeSet<String>,
    /// The tests in it. What they use is not in the sets above.
    tests: Vec<TestUses>,
    /// The functions called where this code runs by itself, `f` or `x.f` as
    /// `(x, f)`: at top level, in a suite, in a hook before the tests.
    started: BTreeSet<(String, Option<String>)>,
    /// Reading a function that runs only where something calls it.
    idle: bool,
    /// The function read next is one the runner calls before the tests.
    starts: bool,
    /// Reading a hook, not only a suite.
    hook: bool,
    /// Reading what a suite's own function holds, not a function inside it.
    suite: bool,
    /// The calls that hand a name on as it is: `(run, rename)` of
    /// `run(rename, 3)`.
    passes: BTreeSet<(String, String)>,
    /// The functions the suites declare, `setup` of the one at 40 as
    /// `setup#40`. The tests use them as they do those of the file.
    helpers: Vec<Declared>,
}

/// `root.member`, `root.a.b(via).member` or `root.member(given)`.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
struct Take {
    root: String,
    via: Vec<String>,
    given: Vec<String>,
    /// Taken from what a method of the root returns.
    result: bool,
    run: bool,
}

/// The root of a parameter or loop variable, whose value is not known here.
const UNKNOWN: &str = "?";

#[derive(Clone, Copy, Debug, Default)]
struct Use {
    /// Other than as `name.member`.
    whole: bool,
    /// Other than in a check that never calls a function:
    /// `expect(name).toBeDefined()`, `name.length`.
    run: bool,
    /// Other than in a `throw` statement.
    live: bool,
    /// As the function of a call, or the object of its method; or assigned.
    called: bool,
    /// Handed to a call, or in a function that is: what runs it may catch
    /// its error.
    handed: bool,
    /// Called, and not in a function that something else runs.
    now: bool,
}

/// What one test uses.
#[derive(Clone, Debug)]
struct TestUses {
    uses: Uses,
    /// The name at the root of its call: `it`. For an `it` that a parameter
    /// holds, the function that was handed the callback, else [`UNKNOWN`].
    runner: String,
    /// It asserts something, or may.
    asserts: bool,
    /// It looks for an error, or may.
    errors: bool,
    /// Those of its names that may be helpers which assert, and whether they
    /// may look for an error too.
    helpers: BTreeMap<String, bool>,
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
    /// Another name of the changed function, as in `export default { f }`.
    alias: bool,
    /// A function under this name, which a use has to call or hand on.
    function: bool,
    /// It leads to the owner only through a `throw`, so only a test that
    /// looks for an error notices.
    thrown: bool,
}

/// Packages whose exports are the test runner's own.
const RUNNERS: [&str; 5] = ["vitest", "@jest/globals", "node:test", "bun:test", "mocha"];

/// Globals that assert nothing, with those of the runner.
const GLOBALS: [&str; 34] = [
    "Array",
    "BigInt",
    "Boolean",
    "Buffer",
    "Date",
    "Error",
    "Infinity",
    "JSON",
    "Map",
    "Math",
    "NaN",
    "Number",
    "Object",
    "Promise",
    "RegExp",
    "Set",
    "String",
    "Symbol",
    "URL",
    "WeakMap",
    "console",
    "document",
    "expect",
    "globalThis",
    "jest",
    "parseFloat",
    "parseInt",
    "process",
    "require",
    "setTimeout",
    "structuredClone",
    "undefined",
    "vi",
    "window",
];

/// The default export of a module, as `import x from` names it.
const DEFAULT: &str = "default";
/// Stands among the properties for an element, `<App />`.
const JSX: &str = "<>";
/// The member of a class component that React calls: what its methods use.
/// `<App />` takes it of `App`, and `<m.App />` takes `App</>` of `m`. A value
/// made from the class, as `const { Item } = App`, has none.
const RENDERED: &str = "</>";

/// `App` of `App</>`, and any other member as it is.
fn plain(member: &str) -> &str {
    member.strip_suffix(RENDERED).unwrap_or(member)
}

/// The member a `new` uses.
const CONSTRUCTOR: &str = "constructor";

/// The reading for one run. Nothing is read before the first owner asks.
pub(crate) struct CallerReachIndex<'a> {
    graph: ModuleGraph<'a>,
    /// Test files with a test that asserts something, and the modules each
    /// one mocks.
    asserting: HashMap<String, Vec<String>>,
    /// Files with any test that ripr reads.
    read: HashSet<String>,
    /// Module path to the files that name it in a specifier.
    importers: OnceCell<HashMap<String, Vec<&'a PathBuf>>>,
    modules: RefCell<HashMap<String, Rc<ModuleNames>>>,
    links: RefCell<HashMap<String, Rc<Importers>>>,
    /// Places no test uses, directly or not.
    unused: RefCell<HashSet<Place>>,
    work: Cell<usize>,
}

impl<'a> CallerReachIndex<'a> {
    pub(crate) fn for_tests(inputs: &'a ModuleGraphInputs<'a>, tests: &[TypeScriptTest]) -> Self {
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
            read: tests
                .iter()
                .map(|test| normalized_path(&test.file))
                .collect(),
            importers: OnceCell::new(),
            modules: RefCell::default(),
            links: RefCell::default(),
            unused: RefCell::default(),
            work: Cell::new(0),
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

    fn names_of(&self, file: &Path) -> Option<Rc<ModuleNames>> {
        let key = normalized_path(file);
        if let Some(known) = self.modules.borrow().get(&key) {
            return Some(Rc::clone(known));
        }
        if self.modules.borrow().len() >= MAX_MODULES {
            return None;
        }
        let source = self.graph.sources.get(&key);
        let names = source.and_then(|source| module_names(file, source));
        let mut names = names.unwrap_or_default();
        let imports = names.imports.iter().enumerate();
        let imports = imports.map(|(at, import)| (&import.source, Link::Import(at)));
        let forwards = names.forwards.iter().enumerate();
        let forwards = forwards.map(|(at, (_, _, source))| (source, Link::Forward(at)));
        let stars = names.stars.iter().map(|source| (source, Link::Star));
        let links: Vec<(&String, Link)> = imports.chain(forwards).chain(stars).collect();
        let mut from: HashMap<String, Vec<Link>> = HashMap::new();
        for (source, link) in links {
            if let Edge::Module(module) = self.graph.resolve(file, source) {
                from.entry(module).or_default().push(link);
            }
        }
        names.from = from;
        // `const cases = () => { it(..) }`: which test it is part of is not
        // read, so all of them count.
        for declared in &mut names.declarations {
            let members = declared.members.iter_mut().map(|(_, uses)| uses);
            for uses in members.chain([&mut declared.uses]) {
                declared.has_tests |= uses.tests.iter().any(|test| test.asserts);
                for test in std::mem::take(&mut uses.tests) {
                    uses.merge_uses(test.uses);
                }
            }
        }
        let mut tests = std::mem::take(&mut names.loose.tests);
        let mut known: HashMap<(String, bool), Option<bool>> = HashMap::new();
        for test in &mut tests {
            let used = test.uses.names.iter();
            test.helpers.extend(used.filter_map(|(name, how)| {
                let known = known.entry((name.clone(), how.called));
                let errors =
                    known.or_insert_with(|| self.may_assert(file, &names, name, how.called));
                Some((name.clone(), (*errors)?))
            }));
        }
        names.loose.tests = tests;
        let names = Rc::new(names);
        self.modules.borrow_mut().insert(key, Rc::clone(&names));
        Some(names)
    }

    /// Whether `name` in a test file may be a helper that asserts, and then
    /// whether it may look for an error: code of the file, of a package, of
    /// other test code, or a global ripr does not know. A module that only
    /// throws may assert, but looks for no error.
    fn may_assert(
        &self,
        file: &Path,
        module: &ModuleNames,
        name: &str,
        called: bool,
    ) -> Option<bool> {
        let mut declared = module.declarations.iter().filter(|it| it.name == name);
        if let Some(first) = declared.next() {
            // A mere literal does neither.
            let does = |it: &Declared| {
                let any = |uses: &Uses| !uses.names.is_empty() || !uses.properties.is_empty();
                any(&it.uses) || it.members.iter().any(|(_, uses)| any(uses))
            };
            // One that a test assigns carries its value to the next.
            return (called || does(first) || declared.any(does)).then_some(true);
        }
        let mut imports = module.imports.iter().filter(|it| it.local == name);
        let Some(import) = imports.next() else {
            return (!GLOBALS.contains(&name)).then_some(true);
        };
        if RUNNERS.contains(&import.source.as_str()) {
            return None;
        }
        let Edge::Module(helper) = self.graph.resolve(file, &import.source) else {
            return Some(true);
        };
        let Some(helper) = self.graph.files.get(&helper) else {
            return Some(true);
        };
        let in_tests = helper.components().any(|part| {
            let part = part.as_os_str().to_string_lossy();
            part.starts_with("test") || matches!(part.as_ref(), "__tests__" | "spec" | "e2e")
        });
        let Some(source) = self.graph.sources.get(&normalized_path(helper)) else {
            return Some(true);
        };
        if in_tests
            || is_test_file(helper)
            || source.contains("expect(")
            || source.contains("assert")
        {
            return Some(true);
        }
        // What a barrel hands on is not read here.
        let barrel = source.contains("export *") || source.contains("export {");
        (barrel || source.contains("throw ")).then_some(false)
    }

    /// Every link to `module`, read once.
    fn links(&self, module: &str) -> Option<Rc<Importers>> {
        if let Some(known) = self.links.borrow().get(module) {
            return Some(Rc::clone(known));
        }
        let mut found = Importers::default();
        for file in self.importers().get(module).into_iter().flatten() {
            let names = self.names_of(file)?;
            for link in names.from.get(module).into_iter().flatten() {
                let name = match *link {
                    Link::Import(at) => names.imports.get(at)?.imported.clone(),
                    Link::Forward(at) => names.forwards.get(at)?.1.clone(),
                    Link::Star => None,
                };
                let importer = || Importer {
                    file: (*file).clone(),
                    path: normalized_module_path(file),
                    module: Rc::clone(&names),
                    link: *link,
                };
                // `require` of an ES module, or a default import of a
                // CommonJS one, is the namespace.
                if name.is_none()
                    || matches!(link, Link::Import(_)) && name.as_deref() == Some(DEFAULT)
                {
                    found.whole.push(importer());
                }
                if let Some(name) = name {
                    found.named.entry(name).or_default().push(importer());
                }
            }
        }
        let found = Rc::new(found);
        self.links
            .borrow_mut()
            .insert(module.to_string(), Rc::clone(&found));
        Some(found)
    }

    /// The nearest test that uses something whose code leads to `owner`.
    pub(crate) fn caller_reach_of(&self, owner: &TypeScriptOwner) -> Option<CallerReach> {
        let unread =
            |file: &PathBuf| is_test_file(file) && !self.read.contains(&normalized_path(file));
        if self.asserting.is_empty() && !self.graph.inputs.sources.keys().any(unread) {
            return None;
        }
        let module = self.names_of(&owner.file)?;
        // A method starts from its class.
        let (name, member) = match &owner.class_name {
            Some(class) => (module.declared_as(class), Some(owner.name.clone())),
            None => (module.declared_as(&owner.name), None),
        };
        let start = Place {
            module: normalized_module_path(&owner.file),
            exported: false,
            thrown: module.throws(&name),
            name,
            member,
            owner: true,
            alias: false,
            function: true,
        };
        // Each place with the one it was reached from.
        let mut seen: HashMap<Place, Option<Place>> = HashMap::from([(start.clone(), None)]);
        let mut queue = VecDeque::from([start]);
        let stem = file_stem(&owner.file);
        let mut used = false;
        while let Some(place) = queue.pop_front() {
            self.work.set(self.work.get() + 1);
            if self.work.get() > MAX_WORK {
                return None;
            }
            let mut tests = Vec::new();
            for next in self.users(&place)? {
                match next {
                    // A test that names the owner itself is the related-test
                    // graph's to read.
                    User::Test(_, None) if place.owner => {}
                    User::Test(test_file, through) => {
                        used = true;
                        if !self.far_below_an_entry(&place, &seen)
                            && !self.replaces(&test_file, &place, &seen)
                            && !self.supplies(&test_file, &place, &seen, owner)
                        {
                            tests.push((test_file, through));
                        }
                    }
                    User::Itself(test_file, how) => {
                        used = true;
                        if !self.replaces(&test_file, &place, &seen)
                            && !self.supplies(&test_file, &place, &seen, owner)
                        {
                            return Some(CallerReach {
                                caller: shown(&place),
                                test_file,
                                how,
                            });
                        }
                    }
                    User::Place(next) => {
                        if !seen.contains_key(&next) && !self.unused.borrow().contains(&next) {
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
                .position(|(file, _)| file_stem(file).split('.').next() == Some(stem.as_str()))
                // `persistAsync.test.ts`
                .or_else(|| {
                    tests
                        .iter()
                        .position(|(file, _)| file_stem(file).starts_with(&stem))
                });
            if !tests.is_empty() {
                let (test_file, through) = tests.swap_remove(named.unwrap_or(0));
                return Some(CallerReach {
                    caller: through.unwrap_or_else(|| shown(&place)),
                    test_file,
                    how: ReachedBy::Caller,
                });
            }
        }
        // A mock hides a test from this function only.
        if !used {
            self.unused.borrow_mut().extend(seen.into_keys());
        }
        None
    }

    /// Whether `place` is the whole default export of the package's entry
    /// file, and the owner lies behind another module of the package. Nearly
    /// every test of such a package starts there (`ky(url)`), so the use says
    /// nothing about one function deep inside.
    fn far_below_an_entry(&self, place: &Place, seen: &HashMap<Place, Option<Place>>) -> bool {
        if place.name != DEFAULT || !matches!(place.member.as_deref(), None | Some(RENDERED)) {
            return false;
        }
        let Some(file) = self.graph.files.get(&place.module) else {
            return false;
        };
        // A component file has one default export and its own tests.
        let extension = file.extension().and_then(|it| it.to_str());
        let is_script = ["ts", "js", "mts", "mjs", "cts", "cjs"]
            .map(Some)
            .contains(&extension);
        let mut importers = self.importers().get(&place.module).into_iter().flatten();
        let is_entry = matches!(file_stem(file).as_str(), "index" | "main" | "mod")
            || importers.all(|importer| is_test_file(importer));
        if !is_script || !is_entry {
            return false;
        }
        // The modules whose declarations stand on the way. One that only
        // passes a name on is no step.
        let mut modules = BTreeSet::new();
        let mut at = Some(place);
        while let Some(place) = at {
            if !place.exported {
                modules.insert(place.module.as_str());
            }
            at = seen.get(place).and_then(Option::as_ref);
        }
        modules.len() > 2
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
        let module = self.graph.files.get(&normalized_module_path(test_file));
        let module = module.and_then(|file| self.names_of(file));
        let mocks = self.asserting.get(&key);
        let mocks = mocks.or(module.as_ref().map(|module| &module.mocks));
        let mocks = mocks.into_iter().flatten();
        let mocks = mocks.map(|mock| self.graph.resolve(test_file, mock));
        let mocked: Vec<Edge> = mocks.collect();
        let mut spied: BTreeSet<&str> = BTreeSet::new();
        for uses in module.iter().flat_map(|module| module.all_uses()) {
            spied.extend(uses.spied.iter().map(String::as_str));
        }
        let source = self.graph.sources.get(&key);
        let mut at = Some(place);
        while let Some(place) = at {
            if mocked.contains(&Edge::Module(place.module.clone())) {
                return true;
            }
            let quoted = |name: &str| {
                source.is_some_and(|source| {
                    ['"', '\'', '`']
                        .iter()
                        .any(|quote| source.contains(&format!("{quote}{name}{quote}")))
                })
            };
            // A computed name may be any that the file quotes.
            let spies = |name: &str| spied.contains(name) || spied.contains("*") && quoted(name);
            if spies(&place.name) || place.member.as_deref().map(plain).is_some_and(spies) {
                return true;
            }
            // Which of a component's methods React calls is not known.
            if !place.exported
                && place.member.as_deref() == Some(RENDERED)
                && let Some(module) = self.graph.files.get(&place.module)
                && let Some(module) = self.names_of(module)
            {
                let mut class = module
                    .declarations
                    .iter()
                    .filter(|it| it.name == place.name);
                if class.any(|it| it.members.iter().any(|(key, _)| spies(key))) {
                    return true;
                }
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
                        .and_then(|file| self.names_of(file))
                        .is_some_and(|module| module.declares(&step.name, member));
                members.insert((member, file.filter(|_| declared)));
                names.insert(&step.name);
            }
            at = seen.get(step).and_then(Option::as_ref);
        }
        files.iter().any(|file| {
            self.names_of(file).is_none_or(|module| {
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

    /// The functions of `importer` that hand `local` itself to one that calls
    /// `member` of it: `const lower = (code) => applyTransform(lowerActions,
    /// code)`.
    fn handing_on(
        &self,
        importer: &Importer,
        local: &str,
        member: &str,
        place: &Place,
    ) -> Vec<User> {
        let Importer {
            file, path, module, ..
        } = importer;
        let calls = |to: &String| self.calls_on_parameter(file, module, to, member);
        let hands_on = |it: &&Declared| {
            it.function && member != CONSTRUCTOR && passed_to(&it.uses, local).iter().any(calls)
        };
        let declared = module.declarations.iter().filter(hands_on);
        declared
            .map(|it| {
                User::Place(Place {
                    module: path.clone(),
                    exported: false,
                    name: it.name.clone(),
                    member: None,
                    owner: false,
                    alias: false,
                    function: true,
                    thrown: place.thrown,
                })
            })
            .collect()
    }

    /// The function that a test of `importer` hands `local` itself to, and
    /// that calls `member` of what it is handed: `applyTransform(rename, 3)`
    /// with `t.apply(a)` in it (#22924).
    fn handed_to(
        &self,
        importer: &Importer,
        local: &str,
        member: &str,
        place: &Place,
    ) -> Option<String> {
        if member == CONSTRUCTOR {
            return None;
        }
        let Importer { file, module, .. } = importer;
        let calls = |callee: &str| self.calls_on_parameter(file, module, callee, member);
        let around = passed_to(&module.loose, local).into_iter();
        let tests = module.loose.tests.iter().flat_map(|test| {
            // The helper may be what asserts.
            let notices = |callee: &String| {
                let helper = test.helpers.get(callee);
                test.asserts && (test.errors || !place.thrown)
                    || helper.is_some_and(|errors| *errors || !place.thrown)
            };
            passed_to(&test.uses, local)
                .into_iter()
                .filter(notices)
                .collect::<Vec<_>>()
        });
        let found = around.chain(tests).find(|callee| calls(callee))?;
        Some(shown_name(&found).to_string())
    }

    /// Whether the function `callee`, of a test file or of a module it imports
    /// from, calls `member` of a parameter.
    fn calls_on_parameter(
        &self,
        file: &Path,
        module: &ModuleNames,
        callee: &str,
        member: &str,
    ) -> bool {
        self.any_declared(file, module, callee, |it| {
            let mut takes = it.uses.takes.get(member).into_iter().flatten();
            it.function && takes.any(|take| take.run && take.root == UNKNOWN && !take.result)
        })
    }

    /// Whether `is` holds for a declaration that `callee` stands for in `file`:
    /// one of the file or one it imports by name.
    fn any_declared(
        &self,
        file: &Path,
        module: &ModuleNames,
        callee: &str,
        is: impl Fn(&Declared) -> bool,
    ) -> bool {
        let any = |module: &ModuleNames, name: &str| {
            let mut named = module.declarations.iter().filter(|it| it.name == name);
            named.any(&is)
        };
        if module.declarations.iter().any(|it| it.name == callee) {
            return any(module, callee);
        }
        module.imports.iter().any(|import| {
            let Some(name) = import
                .imported
                .as_deref()
                .filter(|_| import.local == callee)
            else {
                return false;
            };
            let Edge::Module(helper) = self.graph.resolve(file, &import.source) else {
                return false;
            };
            let helper = self.graph.files.get(&helper);
            helper.and_then(|it| self.names_of(it)).is_some_and(|it| {
                let mut locals = it.exports.iter().filter(|(exported, _)| exported == name);
                locals.any(|(_, local)| any(&it, local))
            })
        })
    }

    /// Whether ripr reads no test of the test file `file` because a helper of
    /// the project declares them, `defineTests(transform, names)`, or hands
    /// out what does: `describeMatrix("utils", (t, { it, expect }) => ..)`
    /// (#22955).
    fn has_helper_tests(&self, file: &Path, module: &ModuleNames) -> bool {
        if self.read.contains(&normalized_path(file)) {
            return false;
        }
        // `it` of a package or a global is a runner ripr does not know, and a
        // helper that the file declares itself may run nothing.
        let handed_out = |name: &str| {
            let mut imports = module.imports.iter().filter(|it| it.local == name);
            imports
                .any(|import| matches!(self.graph.resolve(file, &import.source), Edge::Module(_)))
        };
        let mut tests = module.loose.tests.iter();
        if tests.any(|test| test.asserts && handed_out(&test.runner)) {
            return true;
        }
        let mut called = module.loose.started.iter().filter(|(_, of)| of.is_none());
        called.any(|(name, _)| {
            handed_out(name) && self.any_declared(file, module, name, |it| it.has_tests)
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
        let module = self.names_of(file)?;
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
            place,
        ));
        Some(users)
    }

    fn importing_users(&self, place: &Place) -> Option<Vec<User>> {
        let links = self.links(&place.module)?;
        let named = links.named.get(&place.name).into_iter().flatten();
        let mut users = Vec::new();
        for importer in named {
            self.link_users(place, importer, place.member.clone(), &mut users);
        }
        // `const { a } = require("./m")` of `module.exports = { a }`. The
        // default export of an ES module gives its members to nobody that way.
        let commonjs = place.name == DEFAULT
            && match self.graph.files.get(&place.module) {
                Some(file) => self.names_of(file)?.commonjs,
                None => false,
            };
        // Which value `import m from` takes beside a `default` is not known.
        if commonjs && let Some(member) = place.member.as_ref().filter(|it| *it != DEFAULT) {
            let rendered = member.ends_with(RENDERED).then(|| RENDERED.to_string());
            for importer in links.named.get(plain(member)).into_iter().flatten() {
                self.link_users(place, importer, rendered.clone(), &mut users);
            }
        }
        // What `m` of `import * as m` has to give: `<m.App />` for a component.
        let of_namespace = match place.member.as_deref() {
            Some(RENDERED) => format!("{}{RENDERED}", place.name),
            Some(member) if member.ends_with(RENDERED) => format!("{}.{member}", place.name),
            _ => place.name.clone(),
        };
        for importer in &links.whole {
            let default_import = match importer.link {
                Link::Import(at) => importer.module.imports.get(at)?.imported.is_some(),
                Link::Forward(_) | Link::Star => false,
            };
            let member = match importer.link {
                Link::Star if place.name == DEFAULT => continue,
                Link::Star => place.member.clone(),
                Link::Forward(_) => Some(of_namespace.clone()),
                // Among the named ones.
                Link::Import(_) if place.name == DEFAULT && default_import => continue,
                // `const m = require("./m")` is the object itself.
                Link::Import(_) if commonjs => place.member.clone(),
                // `lib.default()` of `import * as lib`, not `lib.other()`.
                Link::Import(at) if place.name == DEFAULT => {
                    let member = place.member.clone();
                    if importer.module.names_member(DEFAULT) {
                        member.or(Some(DEFAULT.to_string()))
                    } else if importer
                        .module
                        .uses_whole(&importer.module.imports.get(at)?.local)
                    {
                        member
                    } else {
                        continue;
                    }
                }
                // `core.util.width`: the file has to name `width` too.
                Link::Import(_)
                    if place
                        .member
                        .as_deref()
                        .filter(|member| !member.ends_with(RENDERED))
                        .is_some_and(|member| !importer.module.names_member(member)) =>
                {
                    continue;
                }
                Link::Import(_) => Some(of_namespace.clone()),
            };
            self.link_users(place, importer, member, &mut users);
        }
        Some(users)
    }

    /// What uses `place` through one import or re-export, as `member` of it.
    fn link_users(
        &self,
        place: &Place,
        importer: &Importer,
        member: Option<String>,
        users: &mut Vec<User>,
    ) {
        let Importer {
            file,
            path,
            module,
            link,
        } = importer;
        let exported = |name: &str, member: &Option<String>| {
            User::Place(Place {
                module: path.clone(),
                exported: true,
                name: name.to_string(),
                member: member.clone(),
                owner: place.owner,
                alias: place.alias,
                function: place.function,
                thrown: place.thrown,
            })
        };
        let import = match *link {
            Link::Star => {
                // `export { a } from "./other"` beside it wins.
                let mut named = module.exports.iter().map(|(name, _)| name);
                if !named.any(|name| *name == place.name)
                    && !module.forwards.iter().any(|(name, ..)| *name == place.name)
                {
                    users.push(exported(&place.name, &member));
                }
                return;
            }
            Link::Forward(at) => {
                let forward = module.forwards.get(at);
                users.extend(forward.map(|(name, _, _)| exported(name, &member)));
                return;
            }
            Link::Import(at) => match module.imports.get(at) {
                Some(import) => import,
                None => return,
            },
        };
        let locals = std::slice::from_ref(&import.local);
        let mut found = declarations_using(module, path, locals, member.as_deref(), place);
        let helper_tests = is_test_file(file) && self.has_helper_tests(file, module);
        if helper_tests || is_test_file(file) && self.asserting.contains_key(&normalized_path(file))
        {
            // `lib.parse(..)` runs one member of a default export, and which
            // one leads to the owner is not known here.
            let whole = matches!(import.imported.as_deref(), None | Some(DEFAULT));
            if whole
                && place.name == DEFAULT
                && member.is_none()
                && !module.uses_whole(&import.local)
            {
                return;
            }
            // `const r = width(1)` is the related-test graph's to read too.
            if place.owner || place.alias {
                found.retain(|user| !module.called_for(user, &import.local));
            }
            if place.owner && module.calls_as_setup(locals, member.as_deref()) {
                users.push(User::Itself(file.clone(), ReachedBy::Setup));
            }
            if module.tests_use(locals, member.as_deref(), place) {
                users.push(if helper_tests && place.owner {
                    User::Itself(file.clone(), ReachedBy::HelperTests)
                } else {
                    User::Test(file.clone(), None)
                });
                return;
            }
            if let Some(member) = member.as_deref() {
                found.extend(self.handing_on(importer, &import.local, member, place));
            }
            if let Some(through) = used_by_a_test(module, path, found) {
                users.push(User::Test(file.clone(), Some(through)));
            } else if let Some(helper) = member
                .as_deref()
                .and_then(|member| self.handed_to(importer, &import.local, member, place))
            {
                users.push(User::Test(file.clone(), Some(helper)));
            }
            return;
        }
        users.extend(found);
        // `import { a } from ...; export { a };`
        users.extend(
            module
                .exports
                .iter()
                .filter(|(_, local)| *local == import.local)
                .map(|(name, _)| exported(name, &member)),
        );
    }
}

fn file_stem(file: &Path) -> String {
    file.file_stem()
        .map(|stem| stem.to_string_lossy().into_owned())
        .unwrap_or_default()
}

enum User {
    /// A test file, and its own declaration that stands between its tests and
    /// the place: `function Probe() { useLabel("a") }`.
    Test(PathBuf, Option<String>),
    /// A test file that uses the changed function itself, outside any test or
    /// in tests ripr does not read.
    Itself(PathBuf, ReachedBy),
    Place(Place),
}

/// The first of `found`, declarations of a test file, that its tests use, or
/// one that leads to such a declaration.
fn used_by_a_test(module: &ModuleNames, path: &str, found: Vec<User>) -> Option<String> {
    let mut open = VecDeque::from(found);
    let mut seen: BTreeSet<(String, Option<String>)> = BTreeSet::new();
    while let Some(next) = open.pop_front() {
        let User::Place(place) = next else {
            continue;
        };
        if !seen.insert((place.name.clone(), place.member.clone())) {
            continue;
        }
        let names = std::slice::from_ref(&place.name);
        if module.tests_use(names, place.member.as_deref(), &place) {
            return Some(shown(&place));
        }
        open.extend(declarations_using(
            module,
            path,
            names,
            place.member.as_deref(),
            &place,
        ));
    }
    None
}

/// The functions that `uses` hands `local` itself to.
fn passed_to(uses: &Uses, local: &str) -> Vec<String> {
    let to = uses.passes.iter().filter(|(_, handed)| handed == local);
    to.map(|(callee, _)| callee.clone()).collect()
}

/// `setup` of `setup#40`: a suite's own function carries the place of its suite.
fn shown_name(name: &str) -> &str {
    match name.split_once('#') {
        Some((own, at)) if !own.is_empty() && at.bytes().all(|byte| byte.is_ascii_digit()) => own,
        _ => name,
    }
}

/// `name`, or `name.member`, for the message.
fn shown(place: &Place) -> String {
    if shown_name(&place.name) != place.name {
        return shown_name(&place.name).to_string();
    }
    let member = place.member.as_deref().map(plain);
    match member.filter(|member| !member.is_empty()) {
        Some(CONSTRUCTOR) => format!("new {}", place.name),
        Some(member) if place.name == DEFAULT => member.to_string(),
        Some(member) => format!("{}.{member}", place.name),
        None if place.name == DEFAULT => format!("the default export of {}", place.module),
        None => place.name.clone(),
    }
}

/// The declarations of `module` that use one of `locals`, and `member` of it
/// when that is set. `used` is the place they stand for.
fn declarations_using(
    module: &ModuleNames,
    path: &str,
    locals: &[String],
    member: Option<&str>,
    used: &Place,
) -> Vec<User> {
    let made = match member {
        Some(member) if !member.ends_with(RENDERED) => module.made_from(locals, false),
        _ => BTreeSet::new(),
    };
    let uses = |uses: &Uses| {
        uses.has(locals, used.function)
            && member.is_none_or(|it| uses.takes(it, locals, &made, used.function, false))
    };
    // A handler on the way may turn the error into a value.
    let thrown = |declared: &Declared, uses: &Uses| {
        let live = |local: &String| uses.names.get(local).is_some_and(|name| name.live);
        let handed = |local: &String| uses.names.get(local).is_some_and(|name| name.handed);
        !uses.properties.contains_key("catch")
            && !locals.iter().any(handed)
            && (used.thrown || declared.throws || !locals.iter().any(live))
    };
    let mut users = Vec::new();
    for declared in &module.declarations {
        if locals.contains(&declared.name) {
            // `b() { this.a() }` of the class, `b: () => this.a()`, and
            // `static create() { return new Ky(); }`.
            if let Some(member) = member {
                // Its constructor and what runs beside it.
                if member != CONSTRUCTOR && declared.uses.this.contains(member) {
                    users.push(User::Place(Place {
                        thrown: used.thrown,
                        module: path.to_string(),
                        exported: false,
                        name: declared.name.clone(),
                        member: Some(CONSTRUCTOR.to_string()),
                        owner: false,
                        alias: false,
                        function: true,
                    }));
                }
                users.extend(
                    declared
                        .members
                        .iter()
                        .filter(|(key, value)| {
                            key != member && (value.this.contains(member) || uses(value))
                        })
                        .map(|(key, _)| {
                            User::Place(Place {
                                thrown: used.thrown,
                                module: path.to_string(),
                                exported: false,
                                name: declared.name.clone(),
                                member: Some(key.clone()),
                                owner: false,
                                alias: false,
                                function: declared.is_function(key, false),
                            })
                        }),
                );
            }
            continue;
        }
        let place = |member: Option<String>, thrown: bool| {
            User::Place(Place {
                thrown,
                module: path.to_string(),
                exported: false,
                name: declared.name.clone(),
                function: match &member {
                    Some(member) => declared.is_function(member, used.function),
                    // One taken out of an object is what it is there.
                    None => declared.function || declared.is_function("", used.function),
                },
                alias: (used.owner || used.alias)
                    && (declared
                        .functions
                        .get(member.as_deref().unwrap_or_default()))
                    .is_some_and(|itself| !itself),
                member,
                owner: false,
            })
        };
        if uses(&declared.uses) {
            users.push(place(None, thrown(declared, &declared.uses)));
        }
        // A private member is not inherited, and a subclass renders its own.
        if let Some(name) = member
            && !name.starts_with('#')
            && name != RENDERED
            && !declared.replaced.contains(name)
            && (declared.extends.as_ref()).is_some_and(|parent| locals.contains(parent))
            && let User::Place(mut place) = place(Some(name.to_string()), used.thrown)
        {
            place.function = used.function;
            users.push(User::Place(place));
        }
        users.extend(
            declared
                .members
                .iter()
                .filter(|(_, value)| uses(value))
                .map(|(key, value)| place(Some(key.clone()), thrown(declared, value))),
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
        let mut module = ModuleNames {
            esm: ret.program.body.iter().any(|statement| {
                matches!(
                    statement,
                    Statement::ExportAllDeclaration(_)
                        | Statement::ExportDefaultDeclaration(_)
                        | Statement::ExportNamedDeclaration(_)
                )
            }),
            ..ModuleNames::default()
        };
        for statement in &ret.program.body {
            module.read_statement(statement);
        }
        module.supplied.visit_program(&ret.program);
        let helpers = std::mem::take(&mut module.loose.helpers);
        module.declarations.extend(helpers);
        if is_test_file(file) {
            let imports = extract_imports_for_test_file(&ret.program.body);
            let mocks = extract_mocks_from_statements(&ret.program.body, &imports, source, file);
            let mocks = mocks.iter().map(|mock| mock.specifier().to_string());
            module.mocks = mocks.collect();
        }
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

    /// Whether `member` is a function, given that what it uses is one.
    fn is_function(&self, member: &str, used: bool) -> bool {
        let itself = self.functions.get(member);
        itself.is_some_and(|itself| *itself || used)
    }
}

impl ModuleNames {
    fn declares(&self, name: &str, member: &str) -> bool {
        let mut named = self.declarations.iter().filter(|it| it.name == name);
        named.any(|it| it.own(member).is_some())
    }

    /// Whether code around the tests calls one of `locals`, or `member` of it
    /// or of what is made from it: at top level, in a suite, or in a hook that
    /// runs before the tests.
    fn calls_as_setup(&self, locals: &[String], member: Option<&str>) -> bool {
        let mut started = self.loose.started.iter();
        let Some(member) = member else {
            return started.any(|(name, of)| of.is_none() && locals.contains(name));
        };
        let made = self.made_from(locals, false);
        started.any(|(name, of)| {
            of.as_deref() == Some(member)
                && name != UNKNOWN
                && (locals.contains(name) || made.contains(name.as_str()))
        })
    }

    /// Everything the code here uses, by declaration and by test.
    fn all_uses(&self) -> impl Iterator<Item = &Uses> {
        let declared = self.declarations.iter().flat_map(|declared| {
            let members = declared.members.iter().map(|(_, uses)| uses);
            members.chain([&declared.uses])
        });
        declared
            .chain([&self.loose])
            .chain(self.loose.tests.iter().map(|test| &test.uses))
    }

    /// Whether any code here reads a property `member`, or destructures it.
    fn names_member(&self, member: &str) -> bool {
        self.declarations.iter().any(|it| it.name == member)
            || (self.all_uses()).any(|uses| uses.properties.contains_key(member))
    }

    /// The declaration of the changed function `name`: `exports.width` for
    /// `exports.width = (n) => n + 1` when nothing else has the name.
    fn declared_as(&self, name: &str) -> String {
        let written = format!("exports.{name}");
        let declares = |name: &str| self.declarations.iter().any(|it| it.name == name);
        if !declares(name) && declares(&written) {
            return written;
        }
        name.to_string()
    }

    /// Whether the declaration `name` does nothing but throw.
    fn throws(&self, name: &str) -> bool {
        let mut named = self.declarations.iter().filter(|it| it.name == name);
        named.next().is_some_and(|it| it.throws) && named.next().is_none()
    }

    /// The names whose value is made from one of `locals`: `s` after
    /// `s = new Service()`. What a method of such a value returns is not.
    fn made_from(&self, locals: &[String], around: bool) -> BTreeSet<&str> {
        let links = self.links.get_or_init(|| {
            let mut links: BTreeMap<String, Vec<(String, bool)>> = BTreeMap::new();
            for (name, from) in self.all_uses().flat_map(|uses| &uses.made) {
                for (from, itself) in from {
                    let made = links.entry(from.clone()).or_default();
                    made.push((name.clone(), *itself));
                }
            }
            links
        });
        let mut open: Vec<&str> = locals.iter().map(String::as_str).collect();
        open.extend(around.then_some(UNKNOWN));
        let direct = open.len();
        let mut found = BTreeSet::new();
        let mut at = 0;
        while let Some(name) = open.get(at) {
            for (made, itself) in links.get(*name).into_iter().flatten() {
                if (*itself || at < direct) && found.insert(made.as_str()) {
                    open.push(made);
                }
            }
            at += 1;
        }
        found
    }

    /// Whether the tests here use one of `locals`, and `member` of it or of
    /// what is made from it, where a change could be noticed: in code around
    /// the tests, or in a test that asserts. What only leads to a `throw`
    /// takes a test that looks for an error. A helper may do either: any
    /// other than `locals`, or one of them that this file declares and that
    /// says so.
    fn tests_use(&self, locals: &[String], member: Option<&str>, place: &Place) -> bool {
        let names = |uses: &Uses| uses.has(locals, place.function);
        let around = names(&self.loose);
        let instance = member.is_some_and(|member| !member.ends_with(RENDERED));
        let made = match instance {
            true => self.made_from(locals, around),
            false => BTreeSet::new(),
        };
        let has = |uses: &Uses| {
            member.map_or_else(
                || names(uses),
                |it| {
                    uses.takes(
                        it,
                        locals,
                        &made,
                        place.function,
                        instance && (around || names(uses)),
                    )
                },
            )
        };
        has(&self.loose)
            || self.loose.tests.iter().any(|test| {
                let helped = test.helpers.iter().any(|(name, errors)| {
                    if place.thrown && !errors {
                        return false;
                    }
                    // `s.persist(1)` runs the method and asserts nothing.
                    !locals.contains(name) && !made.contains(name.as_str())
                        || self.declarations.iter().any(|it| {
                            let says = |uses: &Uses| uses.says(&ASSERTS) || uses.says(&ERRORS);
                            it.name == *name
                                && (says(&it.uses) || it.members.iter().any(|(_, uses)| says(uses)))
                        })
                });
                has(&test.uses) && (helped || test.asserts && (test.errors || !place.thrown))
            })
    }

    /// Whether `user` is a value here that a call of `local` gives.
    fn called_for(&self, user: &User, local: &str) -> bool {
        let User::Place(place) = user else {
            return false;
        };
        let now = |uses: &Uses| uses.names.get(local).is_some_and(|name| name.now);
        let mut named = self.declarations.iter().filter(|it| it.name == place.name);
        !place.function
            && named.any(|it| match &place.member {
                Some(member) => it
                    .members
                    .iter()
                    .any(|(key, uses)| key == member && now(uses)),
                None => now(&it.uses),
            })
    }

    /// Whether any code here uses `local` other than as `local.member`.
    fn uses_whole(&self, local: &str) -> bool {
        self.all_uses()
            .any(|uses| uses.names.get(local).is_some_and(|name| name.whole))
    }

    fn read_statement(&mut self, statement: &Statement<'_>) {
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
                            function: true,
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
                if let Statement::ExpressionStatement(statement) = statement {
                    self.read_member_write(&statement.expression);
                }
                self.loose.visit_statement(statement);
            }
        }
    }

    /// `util.width = f`, `Object.assign(S.prototype, { width: f })`: the
    /// member leads where `f` does.
    fn read_member_write(&mut self, written: &Expression<'_>) {
        match written {
            Expression::AssignmentExpression(it) if it.operator.is_assign() => {
                if let Some(target) = it.left.as_member_expression()
                    && let Some(member) = target.static_property_name()
                {
                    self.replace_member(written_name(target.object()), member, &it.right);
                }
            }
            Expression::CallExpression(call) => {
                if let Some((names, _)) = callee_chain(&call.callee)
                    && names == ["assign", "Object"]
                    && let [target, .., Argument::ObjectExpression(from)] =
                        call.arguments.as_slice()
                    && let Some(target) = target.as_expression()
                {
                    for property in &from.properties {
                        if let ObjectPropertyKind::ObjectProperty(property) = property
                            && let Some(member) = property.key.static_name()
                        {
                            match self.exports_object(target) {
                                Some(kept) => self.export_member(kept, &member, &property.value),
                                None => {
                                    self.replace_member(
                                        written_name(target),
                                        &member,
                                        &property.value,
                                    );
                                }
                            }
                        }
                    }
                }
            }
            _ => {}
        }
    }

    fn replace_member(&mut self, name: &str, member: &str, value: &Expression<'_>) {
        let uses = uses_of(|uses| uses.visit_expression(value));
        // `f` calls the one before it, or `const old = util.width` does.
        let before = |uses: &Uses| {
            let mut takes = uses.takes.get(member).into_iter().flatten();
            takes.any(|take| take.root == name || matches!(&*take.root, "module" | "exports"))
        };
        let mut loaded = self.declarations.iter().filter(|it| !it.function);
        if before(&uses) || loaded.any(|it| before(&it.uses)) {
            return;
        }
        for declared in self.declarations.iter_mut().filter(|it| it.name == name) {
            // One it did not have is a member from now on.
            let had = declared.members.iter().any(|(key, _)| key == member);
            // React may call the one it had.
            (declared.members).retain(|(key, _)| plain(key) != member && !(had && key == RENDERED));
            declared.members.push((member.to_string(), uses.clone()));
            // A subclass no longer inherits it.
            declared.replaced.insert(member.to_string());
            declared.functions.remove(member);
            let kind = function_kind(value);
            (declared.functions).extend(kind.map(|kind| (member.to_string(), kind)));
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
                    let names = declarator.id.get_binding_identifiers();
                    let names = names.iter().map(|name| name.name.to_string());
                    self.loose.makes(names, init);
                    let first = self.declarations.len();
                    for name in declarator.id.get_binding_identifiers() {
                        self.declarations
                            .push(declared_value(name.name.to_string(), init));
                    }
                    // `const { Item } = App` is no component `App`.
                    if !matches!(declarator.id, BindingPattern::BindingIdentifier(_)) {
                        for declared in &mut self.declarations[first..] {
                            declared.members.retain(|(key, _)| key != RENDERED);
                        }
                    }
                    // `const { persist } = api` reads `persist` of it.
                    if let BindingPattern::ObjectPattern(object) = &declarator.id {
                        for property in &object.properties {
                            if let Some(key) = property.key.static_name()
                                && let Some(local) = property.value.get_binding_identifier()
                                && let Some(declared) = self
                                    .declarations
                                    .iter_mut()
                                    .rfind(|it| *it.name == *local.name)
                            {
                                declared.uses.use_member(&key, root_of(init), true);
                                declared.functions.insert(String::new(), false);
                            }
                        }
                    }
                }
            }
            Declaration::FunctionDeclaration(function) => {
                if let Some(id) = &function.id {
                    let mut from = Made::default();
                    from.visit_function(function, ScopeFlags::empty());
                    self.loose.made.push((id.name.to_string(), from.0));
                    self.declarations.push(Declared {
                        name: id.name.to_string(),
                        uses: uses_of(|uses| {
                            uses.visit_function(function, ScopeFlags::empty());
                        }),
                        function: true,
                        throws: only_throws(function.body.as_deref()),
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

    /// Reads `module.exports = f` and `exports.a = f`; `false` for another
    /// statement.
    fn assign(&mut self, expression: &Expression<'_>) -> bool {
        let Expression::AssignmentExpression(assignment) = expression else {
            return false;
        };
        if self.esm || !assignment.operator.is_assign() {
            return false;
        }
        // `exports = module.exports = f` and `exports.a = exports.b = f`.
        let is_exports = |target: &AssignmentTarget<'_>| matches!(target, AssignmentTarget::AssignmentTargetIdentifier(it) if it.name == "exports");
        let mut value = &assignment.right;
        let mut exports_too = false;
        while let Expression::AssignmentExpression(inner) = value {
            exports_too |= is_exports(&inner.left);
            value = &inner.right;
        }
        let chained = matches!(assignment.right, Expression::AssignmentExpression(_));
        if is_exports(&assignment.left) {
            self.exports_kept = false;
            let read = chained && self.assign(&assignment.right);
            self.exports_kept = read && self.commonjs;
            return read;
        }
        let Some(target) = assignment.left.as_member_expression() else {
            return false;
        };
        let named = |name: &str| matches!(value, Expression::Identifier(it) if it.name == name);
        if target.is_specific_member_access("module", "exports") {
            if named("exports") {
                // Back to an object that is no longer followed.
                if self.commonjs && !self.exports_kept {
                    self.exports.clear();
                }
                return true;
            }
            self.commonjs = true;
            // It takes the place of the object that `exports.a` was set on.
            self.exports.retain(|(name, _)| name == DEFAULT);
            let local = match value {
                // Which of two values the file exports depends on what runs.
                _ if !self.exports.is_empty() => {
                    self.exports.clear();
                    String::new()
                }
                Expression::Identifier(name) => name.name.to_string(),
                value => {
                    self.declarations
                        .push(declared_value(DEFAULT.to_string(), value));
                    DEFAULT.to_string()
                }
            };
            self.exports.push((DEFAULT.to_string(), local));
            self.exports_kept = exports_too;
            return true;
        }
        let Some(property) = target.static_property_name() else {
            return false;
        };
        let Some(kept) = self.exports_object(target.object()) else {
            return self.assign_below(target.object(), property, value);
        };
        if chained {
            self.assign(&assignment.right);
        }
        self.export_member(kept, property, value);
        true
    }

    /// Reads `exports.a.b = f`, where `target` is `exports.a`.
    fn assign_below(
        &mut self,
        target: &Expression<'_>,
        property: &str,
        value: &Expression<'_>,
    ) -> bool {
        let Some(target) = target.as_member_expression() else {
            return false;
        };
        let Some(name) = target.static_property_name() else {
            return false;
        };
        let Some(kept) = self.exports_object(target.object()) else {
            return false;
        };
        let of = if self.commonjs { DEFAULT } else { name };
        let local = self.exports.iter().find(|(exported, _)| exported == of);
        if let Some((_, local)) = local.cloned().filter(|_| kept) {
            if self.commonjs {
                // What `a` leads to is no longer known.
                for declared in self.declarations.iter_mut().filter(|it| it.name == local) {
                    declared.members.retain(|(key, _)| plain(key) != name);
                }
            } else {
                self.replace_member(&local, property, value);
            }
        }
        true
    }

    /// Whether `target` is `module.exports` or `exports`, and then whether the
    /// file exports that object.
    fn exports_object(&self, target: &Expression<'_>) -> Option<bool> {
        match target {
            Expression::Identifier(it) => {
                (it.name == "exports" && !self.esm).then_some(!self.commonjs || self.exports_kept)
            }
            target => (target.as_member_expression())
                .is_some_and(|it| !self.esm && it.is_specific_member_access("module", "exports"))
                .then_some(true),
        }
    }

    /// Sets `property` of what the file exports, if that is `kept`.
    fn export_member(&mut self, kept: bool, property: &str, value: &Expression<'_>) {
        if self.commonjs {
            // `exports` alone may no longer be what the file exports.
            let default = self.exports.iter().find(|(name, _)| name == DEFAULT);
            if let Some((_, local)) = default.cloned().filter(|_| kept) {
                if self.declarations.iter().any(|it| it.name == local) {
                    self.replace_member(&local, property, value);
                } else {
                    // A member of another module's object is not replaced here.
                    self.exports.clear();
                }
            }
            return;
        }
        let before = |(exported, _): &(String, String)| exported == property;
        if let Expression::Identifier(name) = value {
            self.exports.retain(|it| !before(it));
            self.exports
                .push((property.to_string(), name.name.to_string()));
            return;
        }
        // The last value counts, unless it is made from the one before it.
        let name = format!("exports.{property}");
        let mut declared = declared_value(name.clone(), value);
        self.declarations.retain(|it| it.name != name);
        if declared.uses.takes.contains_key(property)
            && let Some((_, local)) = self.exports.iter().find(|it| before(it))
        {
            declared.uses.use_name(local, true, true);
        }
        self.declarations.push(declared);
        self.exports.retain(|it| !before(it));
        self.exports.push((property.to_string(), name));
    }
}

/// `S` of `S` and `S.prototype`, nothing for a longer path.
fn written_name<'e>(target: &'e Expression<'_>) -> &'e str {
    match looked(target) {
        Some((name, of)) if of.is_empty() || of == ["prototype"] => name,
        _ => "",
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
        let mut functions = BTreeMap::new();
        for property in &object.properties {
            if let ObjectPropertyKind::ObjectProperty(property) = property
                && property.kind == PropertyKind::Init
                && let Some(key) = property.key.static_name()
            {
                let kind = function_kind(&property.value);
                functions.extend(kind.map(|kind| (key.to_string(), kind)));
            }
            let uses = uses_of(|uses| uses.visit_object_property_kind(property));
            let key = match property {
                ObjectPropertyKind::ObjectProperty(property) => property.key.static_name(),
                ObjectPropertyKind::SpreadProperty(_) => None,
            };
            let accessor = matches!(property, ObjectPropertyKind::ObjectProperty(it)
                if it.kind != PropertyKind::Init);
            if let ObjectPropertyKind::ObjectProperty(property) = property
                && let Some(key) = &key
            {
                let key = format!("{key}{RENDERED}");
                members.remove(&key);
                if let Some(uses) = rendered(&property.value) {
                    functions.insert(key.clone(), true);
                    members.insert(key, uses);
                }
            }
            match key {
                // The last of two wins; a getter and a setter are one.
                Some(key) if !accessor => drop(members.insert(key.to_string(), uses)),
                Some(key) => members.entry(key.to_string()).or_default().merge_uses(uses),
                None => rest.merge_uses(uses),
            }
        }
        return Declared {
            name,
            uses: rest,
            members: members.into_iter().collect(),
            functions,
            ..Declared::default()
        };
    }
    if let Expression::ClassExpression(class) = value {
        return declared_class(name, class);
    }
    let rendered = rendered(value).map(|uses| (RENDERED.to_string(), uses));
    Declared {
        name,
        uses: uses_of(|uses| uses.visit_expression(value)),
        function: is_function(value),
        functions: (function_kind(value).into_iter())
            .map(|kind| (String::new(), kind))
            .chain(rendered.iter().map(|(key, _)| (key.clone(), true)))
            .collect(),
        members: rendered.into_iter().collect(),
        throws: match value {
            Expression::ArrowFunctionExpression(arrow) => only_throws(Some(&arrow.body)),
            Expression::FunctionExpression(function) => only_throws(function.body.as_deref()),
            _ => false,
        },
        ..Declared::default()
    }
}

/// What rendering `value` renders: `App` of `App`, `memo(App)` and
/// `withRouter(connect(f)(App))`.
fn rendered(value: &Expression<'_>) -> Option<Uses> {
    fn read_rendered(value: &Expression<'_>, uses: &mut Uses) {
        match value.get_inner_expression() {
            Expression::CallExpression(call) => {
                let arguments = call.arguments.iter().filter_map(Argument::as_expression);
                arguments.for_each(|argument| read_rendered(argument, uses));
            }
            value => uses.renders(value),
        }
    }
    let uses = uses_of(|uses| read_rendered(value, uses));
    (!uses.takes.is_empty()).then_some(uses)
}

/// Whether `value` is a function itself, or only when what it names is one.
fn function_kind(value: &Expression<'_>) -> Option<bool> {
    match value.get_inner_expression() {
        value if is_function(value) => Some(true),
        Expression::ConditionalExpression(either) => {
            function_kind(&either.consequent).and(function_kind(&either.alternate))
        }
        Expression::LogicalExpression(either) => {
            function_kind(&either.left).and(function_kind(&either.right))
        }
        // `typeof f` is a word.
        Expression::UnaryExpression(_) => None,
        value => looked(value).map(|_| false),
    }
}

fn is_function(value: &Expression<'_>) -> bool {
    matches!(
        value.get_inner_expression(),
        Expression::ArrowFunctionExpression(_) | Expression::FunctionExpression(_)
    )
}

/// Whether the body ends in a `throw` that nothing before it can avoid.
fn only_throws(body: Option<&FunctionBody<'_>>) -> bool {
    let Some([before @ .., Statement::ThrowStatement(_)]) =
        body.map(|body| body.statements.as_slice())
    else {
        return false;
    };
    before.iter().all(|statement| {
        matches!(
            statement,
            Statement::VariableDeclaration(_) | Statement::ExpressionStatement(_)
        )
    })
}

/// A named method, getter, setter or function field is a member; a
/// constructor, another field, a static block and a decorator run for
/// everyone who uses the class.
fn declared_class(name: String, class: &Class<'_>) -> Declared {
    let mut members: BTreeMap<String, Uses> = BTreeMap::new();
    let mut rest = Uses::default();
    let mut functions = BTreeMap::new();
    let mut replaced = BTreeSet::new();
    for decorator in &class.decorators {
        rest.visit_decorator(decorator);
    }
    let parent = class.super_class.as_ref();
    let extends = match parent.map(Expression::get_inner_expression) {
        Some(Expression::Identifier(parent)) => {
            rest.use_name(parent.name.as_str(), false, true);
            Some(parent.name.to_string())
        }
        Some(parent) => {
            rest.visit_expression(parent);
            None
        }
        None => None,
    };
    // React calls the methods of `class App extends React.Component`.
    let component = class.super_class.as_ref().is_some_and(|parent| {
        let parent = parent.get_inner_expression();
        let called = match parent {
            Expression::Identifier(name) => Some(name.name.as_str()),
            parent => parent
                .as_member_expression()
                .and_then(MemberExpression::static_property_name),
        };
        called.is_some_and(|name| matches!(name, "Component" | "PureComponent"))
            || class.body.body.iter().any(|element| {
                element.static_name().as_deref() == Some("render")
                    && uses_of(|uses| uses.visit_class_element(element))
                        .properties
                        .contains_key(JSX)
            })
    });
    for element in &class.body.body {
        let key = match element {
            ClassElement::MethodDefinition(method) if !method.kind.is_constructor() => {
                member_key(&method.key)
            }
            ClassElement::PropertyDefinition(field)
                if field.value.as_ref().is_some_and(is_function) =>
            {
                member_key(&field.key)
            }
            _ => None,
        };
        let uses = uses_of(|uses| uses.visit_class_element(element));
        if component && !element.r#static() {
            let rendered = members.entry(RENDERED.to_string()).or_default();
            rendered.merge_uses(uses.clone());
            functions.insert(RENDERED.to_string(), true);
        }
        let given = match element {
            ClassElement::MethodDefinition(method) => method.value.body.is_some(),
            ClassElement::PropertyDefinition(field) => field.value.is_some(),
            _ => false,
        };
        if let Some(name) = element.static_name().filter(|_| given)
            && !uses.properties.contains_key(&format!("super.{name}"))
        {
            replaced.insert(name.to_string());
        }
        match key {
            Some(key) => {
                let accessor = matches!(element, ClassElement::MethodDefinition(method)
                    if method.kind.is_accessor());
                if !accessor {
                    functions.insert(key.clone(), true);
                }
                members.entry(key).or_default().merge_uses(uses);
            }
            None => rest.merge_uses(uses),
        }
    }
    Declared {
        name,
        uses: rest,
        members: members.into_iter().collect(),
        functions,
        extends,
        replaced,
        ..Declared::default()
    }
}

/// `a`, or `#a` for a private member.
fn member_key(key: &PropertyKey<'_>) -> Option<String> {
    match key {
        PropertyKey::PrivateIdentifier(private) => Some(format!("#{}", private.name)),
        key => key.static_name().map(|name| name.to_string()),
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
    fn merge_uses(&mut self, mut other: Self) {
        // The smaller into the larger: a long function has many blocks.
        if self.names.len() < other.names.len() {
            std::mem::swap(&mut self.names, &mut other.names);
        }
        for (name, more) in other.names {
            self.note(&name, more);
        }
        for (name, run) in other.properties {
            *self.properties.entry(name).or_default() |= run;
        }
        self.this.extend(other.this);
        for (name, more) in other.takes {
            self.takes.entry(name).or_default().extend(more);
        }
        self.made.extend(other.made);
        self.tests.extend(other.tests);
        self.spied.extend(other.spied);
        self.started.extend(other.started);
        self.passes.extend(other.passes);
        self.helpers.extend(other.helpers);
    }

    fn note(&mut self, name: &str, more: Use) {
        let used = match self.names.get_mut(name) {
            Some(used) => used,
            None => self.names.entry(name.to_string()).or_default(),
        };
        used.whole |= more.whole;
        used.run |= more.run;
        used.live |= more.live;
        used.called |= more.called;
        used.handed |= more.handed;
        used.now |= more.now;
    }

    fn called(&mut self, name: &str) {
        let (called, now) = (true, true);
        self.note(
            name,
            Use {
                called,
                now,
                ..Use::default()
            },
        );
    }

    fn property(&mut self, name: &str, run: bool) {
        *self.properties.entry(name.to_string()).or_default() |= run;
    }

    /// A use of `name` that is `whole` and `run` or not.
    fn use_name(&mut self, name: &str, whole: bool, run: bool) {
        let used = Use {
            whole,
            run,
            live: !self.in_throw,
            handed: self.handed,
            ..Use::default()
        };
        self.note(name, used);
    }

    /// `member` of `object`.
    fn use_member(&mut self, member: &str, (root, via, result): Root, run: bool) {
        self.property(member, run);
        let given = std::mem::take(&mut self.given);
        self.takes
            .entry(member.to_string())
            .or_default()
            .insert(Take {
                root,
                via,
                given,
                result,
                run,
            });
    }

    /// `<App />`, `<m.App />` and `createElement(App)`.
    fn renders(&mut self, component: &Expression<'_>) {
        if let Some((name, members)) = looked(component) {
            let member = format!("{}{RENDERED}", members.join("."));
            self.use_name(name, members.is_empty(), true);
            self.use_member(&member, (name.to_string(), Vec::new(), false), true);
        }
    }

    /// Notes that `names` get their value from `value`.
    fn makes(&mut self, names: impl IntoIterator<Item = String>, value: &Expression<'_>) {
        let mut from = Made::default();
        from.visit_expression(value);
        self.made
            .extend(names.into_iter().map(|name| (name, from.0.clone())));
    }

    /// Gives the names bound in the scope at `at` a name of their own, so that
    /// `s` of one suite is not `s` of another.
    fn close_scope(&mut self, bound: &BTreeSet<String>, unknown: &BTreeSet<String>, at: u32) {
        let own = |name: &mut String| {
            if unknown.contains(name) {
                *name = UNKNOWN.to_string();
            } else if bound.contains(name) {
                *name = format!("{name}#{at}");
            }
        };
        self.started = std::mem::take(&mut self.started)
            .into_iter()
            .filter(|(name, of)| of.is_some() || !bound.contains(name))
            .map(|(mut name, of)| {
                own(&mut name);
                (name, of)
            })
            .collect();
        self.passes = std::mem::take(&mut self.passes)
            .into_iter()
            .map(|(mut callee, mut handed)| {
                own(&mut callee);
                own(&mut handed);
                (callee, handed)
            })
            .collect();
        for takes in self.takes.values_mut() {
            *takes = std::mem::take(takes)
                .into_iter()
                .map(|mut take| {
                    let names = take.via.iter_mut().chain(&mut take.given);
                    names.chain([&mut take.root]).for_each(own);
                    take
                })
                .collect();
        }
        for (name, from) in &mut self.made {
            own(name);
            if from.keys().any(|name| bound.contains(name)) {
                let renamed = std::mem::take(from).into_iter().map(|(mut name, itself)| {
                    own(&mut name);
                    (name, itself)
                });
                *from = renamed.collect();
            }
        }
    }

    /// Reads a function or block at `at` with names of its own.
    fn read_scope(&mut self, at: u32, read: impl FnOnce(&mut Self)) {
        let mut inner = Self {
            in_throw: self.in_throw,
            handed: self.handed,
            idle: self.idle,
            hook: self.hook,
            ..Self::default()
        };
        read(&mut inner);
        let bound = std::mem::take(&mut inner.bound);
        let helpers: BTreeSet<String> = inner
            .helpers
            .iter()
            .filter(|helper| bound.contains(&helper.name))
            .map(|helper| helper.name.clone())
            .collect();
        if !bound.is_empty() {
            let unknown = std::mem::take(&mut inner.unknown);
            inner.close_scope(&bound, &unknown, at);
            for test in &mut inner.tests {
                test.uses.close_scope(&bound, &unknown, at);
                if unknown.contains(&test.runner) {
                    test.runner = UNKNOWN.to_string();
                } else if bound.contains(&test.runner) {
                    test.runner = format!("{}#{at}", test.runner);
                }
            }
            for helper in &mut inner.helpers {
                helper.uses.close_scope(&bound, &unknown, at);
                if bound.contains(&helper.name) {
                    helper.name = format!("{}#{at}", helper.name);
                }
            }
        }
        for name in bound {
            let own = format!("{name}#{at}");
            let is_helper = helpers.contains(&name);
            let used = inner.names.remove(&name);
            if let Some(used) = used.filter(|_| is_helper) {
                inner.names.insert(own.clone(), used);
            }
            for test in &mut inner.tests {
                // One that the test calls may be a helper.
                let used = test.uses.names.remove(&name);
                if used.is_some_and(|used| used.called) {
                    test.helpers.insert(own.clone(), true);
                }
                if let Some(used) = used.filter(|_| is_helper) {
                    test.uses.names.insert(own.clone(), used);
                }
            }
            for helper in &mut inner.helpers {
                let used = helper.uses.names.remove(&name);
                if let Some(used) = used.filter(|_| is_helper) {
                    helper.uses.names.insert(own.clone(), used);
                }
            }
        }
        inner.names.values_mut().for_each(|used| used.now = false);
        self.merge_uses(inner);
    }

    /// Reads the body of a function, which runs by itself only where the runner
    /// calls it before the tests.
    fn read_function(&mut self, at: u32, read: impl FnOnce(&mut Self)) {
        let starts = std::mem::take(&mut self.starts);
        let around = self.idle;
        self.idle |= !starts;
        let suite = starts && !self.hook;
        self.read_scope(at, |uses| {
            uses.suite = suite;
            read(uses);
        });
        self.idle = around;
    }

    /// Reads a function that a suite declares as `name` as a declaration of its
    /// own, so only what calls it uses what it uses (#22909). Tests in it are
    /// tests of the suite.
    fn read_helper(&mut self, name: &str, throws: bool, read: impl FnOnce(&mut Self)) {
        let mut uses = uses_of(read);
        self.tests.append(&mut uses.tests);
        self.helpers.push(Declared {
            name: name.to_string(),
            uses,
            function: true,
            throws,
            ..Declared::default()
        });
    }

    /// Notes the call of `f`, or of `x.f` as `(x, f)`, in code that runs.
    fn start(&mut self, name: &str, member: Option<&str>) {
        if !self.idle {
            let member = member.map(ToString::to_string);
            self.started.insert((name.to_string(), member));
        }
    }

    /// Reads what a suite, or a hook before the tests, is given: its function
    /// runs by itself.
    fn started_arguments(&mut self, arguments: &[Argument<'_>]) {
        for argument in arguments {
            // `beforeEach(reset)`
            if let Argument::Identifier(name) = argument {
                self.start(name.name.as_str(), None);
            }
            self.starts = function_of(argument).is_some();
            self.visit_argument(argument);
            self.starts = false;
        }
    }

    /// Whether a name here has one of `words` in it.
    fn says(&self, words: &[&str]) -> bool {
        self.names.keys().chain(self.properties.keys()).any(|name| {
            let name = name.to_ascii_lowercase();
            words.iter().any(|word| name.contains(word))
        })
    }

    /// Reads a test's body. `handed` says that the runner hands it something
    /// it could assert with.
    fn test_body(&mut self, runner: &str, body: &Argument<'_>, handed: bool) {
        let mut uses = uses_of(|uses| uses.visit_argument(body));
        for inner in std::mem::take(&mut uses.tests) {
            uses.merge_uses(inner.uses);
        }
        let errors = uses.says(&ERRORS);
        self.tests.push(TestUses {
            runner: runner.to_string(),
            asserts: handed || errors || uses.says(&ASSERTS),
            errors,
            helpers: BTreeMap::new(),
            uses,
        });
    }

    /// Notes a function, or a value, that a check looks at.
    fn look(&mut self, (name, members): (&str, Vec<&str>), whole: bool) {
        self.use_name(name, whole && members.is_empty(), false);
        if name == "this" {
            self.this.extend(members.first().map(ToString::to_string));
        }
        for member in members {
            self.use_member(member, (name.to_string(), Vec::new(), false), false);
        }
    }

    /// `expect(f).toBeDefined()`, `expect(f).to.be.a("function")` and
    /// `assert.ok(f)` look at `f` without calling it.
    fn looks(
        &mut self,
        names: &[&str],
        call: &CallExpression<'_>,
        checked: Option<&[Argument<'_>]>,
    ) -> bool {
        let (whole, arguments) = match names {
            [matcher, between @ .., "expect"]
                if (LOOKS.contains(matcher)
                    || matcher.starts_with("toHaveBeen")
                    || matcher.starts_with("toBeCalled")
                    || of_mock(matcher))
                    && between.iter().all(|name| LINKS.contains(name)) =>
            {
                // `toEqual([2])` reads a value, `toBeDefined()` hardly.
                let reads = matches!(
                    *matcher,
                    "toBe" | "toEqual" | "toStrictEqual" | "toHaveLength" | "equal" | "eql" | "eq"
                ) || *matcher == "toHaveProperty" && call.arguments.len() > 1;
                if checked.is_none() {
                    return false;
                }
                self.visit_arguments(&call.arguments);
                (reads, checked)
            }
            [
                "ok" | "isOk" | "exists" | "isDefined" | "isFunction",
                "assert",
            ]
            | ["assert"]
            | ["mocked", ..]
            | [_, "assert", "sinon"] => (false, Some(call.arguments.as_slice())),
            _ => return false,
        };
        let Some([first, rest @ ..]) = arguments else {
            return false;
        };
        if let Some(root) = names.last() {
            self.use_name(root, false, false);
        }
        match first.as_expression().and_then(looked) {
            Some(target) => self.look(target, whole),
            None => self.visit_argument(first),
        }
        for argument in rest {
            self.visit_argument(argument);
        }
        true
    }

    /// Whether one of `locals` is used. A `function` has to be called or
    /// handed on.
    fn has(&self, locals: &[String], function: bool) -> bool {
        locals.iter().any(|local| {
            let used = self.names.get(local);
            used.is_some_and(|used| used.run || !function)
        })
    }

    /// Whether `member` is taken from one of `locals`, from what is `made` of
    /// one, or, with `unknown`, from a parameter.
    fn takes(
        &self,
        member: &str,
        locals: &[String],
        made: &BTreeSet<&str>,
        function: bool,
        unknown: bool,
    ) -> bool {
        self.takes.get(member).into_iter().flatten().any(|take| {
            let is_local = |name: &String| locals.contains(name);
            (take.run || !function)
                && (is_local(&take.root)
                    // `module.get(Service)` takes no `get` of the service.
                    || !take.given.iter().any(is_local)
                        && (!take.result && made.contains(take.root.as_str())
                            || take.via.iter().any(is_local)
                            || take.root == UNKNOWN && unknown))
        })
    }
}

/// The names a value is made from, and whether other than as the object of a
/// method call. An object handed to a call says little: `{ providers: [S] }`.
#[derive(Default)]
struct Made(BTreeMap<String, bool>);

impl Made {
    fn arguments(&mut self, arguments: &[Argument<'_>]) {
        for argument in arguments {
            if !matches!(
                argument,
                Argument::ObjectExpression(_) | Argument::ArrayExpression(_)
            ) {
                self.visit_argument(argument);
            }
        }
    }
}

impl<'a> Visit<'a> for Made {
    fn visit_identifier_reference(&mut self, name: &IdentifierReference<'a>) {
        self.0.insert(name.name.to_string(), true);
    }

    fn visit_call_expression(&mut self, call: &CallExpression<'a>) {
        match callee_chain(&call.callee) {
            Some((names, _)) if names.first().is_some_and(|name| STUBS.contains(name)) => return,
            Some((names, _)) if names.len() > 1 => {
                let root = names.last().map(ToString::to_string);
                self.0.entry(root.unwrap_or_default()).or_default();
            }
            _ => self.visit_expression(&call.callee),
        }
        self.arguments(&call.arguments);
    }

    fn visit_new_expression(&mut self, new: &NewExpression<'a>) {
        self.visit_expression(&new.callee);
        self.arguments(&new.arguments);
    }

    fn visit_ts_type(&mut self, _: &TSType<'a>) {}
}

/// Calls that make a stand-in for the class they are handed.
const STUBS: [&str; 4] = ["createMockInstance", "createStubInstance", "mock", "mocked"];

fn names_in(arguments: &[Argument<'_>]) -> Vec<String> {
    let name = |argument: &Argument<'_>| match argument {
        Argument::Identifier(name) => Some(name.name.to_string()),
        _ => None,
    };
    arguments.iter().filter_map(name).collect()
}

/// A name, the names handed to calls after it, and whether one of those calls
/// is of a method.
type Root = (String, Vec<String>, bool);

/// The name at the root of `root.a(via).b`: `this`, nothing for a literal.
fn root_of(object: &Expression<'_>) -> Root {
    let mut via = Vec::new();
    let mut result = false;
    let mut at = object.get_inner_expression();
    let root = loop {
        at = match at {
            Expression::Identifier(name) => break name.name.as_str(),
            Expression::ThisExpression(_) => break "this",
            Expression::AwaitExpression(wait) => wait.argument.get_inner_expression(),
            Expression::CallExpression(call) => {
                via.extend(names_in(&call.arguments));
                let callee = call.callee.get_inner_expression();
                result |= callee.as_member_expression().is_some();
                callee
            }
            Expression::NewExpression(new) => {
                via.extend(names_in(&new.arguments));
                new.callee.get_inner_expression()
            }
            Expression::ArrayExpression(_)
            | Expression::RegExpLiteral(_)
            | Expression::StringLiteral(_)
            | Expression::TemplateLiteral(_) => break "",
            other => match other.as_member_expression() {
                Some(member) => member.object().get_inner_expression(),
                None => break UNKNOWN,
            },
        };
    };
    (root.to_string(), via, result)
}

/// What jest, vitest and sinon add to a function that stands in for another.
fn of_mock(name: &str) -> bool {
    const SPIED: [&str; 4] = ["called", "calledOnce", "calledTwice", "calledThrice"];
    const STARTS: [&str; 8] = [
        "calledOnceWith",
        "calledWith",
        "mockClear",
        "mockImplementation",
        "mockName",
        "mockRe",
        "mockThrow",
        "notCalled",
    ];
    matches!(name, "mock" | "callCount")
        || SPIED.contains(&name)
        || STARTS.iter().any(|start| name.starts_with(start))
}

/// `f`, `!!f`, `typeof f` or `api.f`: the name and the members after it.
fn looked<'e>(expression: &'e Expression<'_>) -> Option<(&'e str, Vec<&'e str>)> {
    match expression.get_inner_expression() {
        Expression::Identifier(name) => Some((name.name.as_str(), Vec::new())),
        Expression::ThisExpression(_) => Some(("this", Vec::new())),
        Expression::UnaryExpression(unary)
            if matches!(
                unary.operator,
                UnaryOperator::LogicalNot | UnaryOperator::Typeof
            ) =>
        {
            looked(&unary.argument)
        }
        other => {
            let member = other.as_member_expression()?;
            let (root, mut members) = looked(member.object())?;
            members.push(member.static_property_name()?);
            Some((root, members))
        }
    }
}

/// The names of `a.b(..).c`, from the last to the first, and the arguments of
/// the first call: `it.skip.each(rows)(..)`, `expect(f).not.toBe(..)`.
fn callee_chain<'e, 'a>(
    callee: &'e Expression<'a>,
) -> Option<(Vec<&'e str>, Option<&'e [Argument<'a>]>)> {
    let mut names = Vec::new();
    let mut arguments = None;
    let mut at = callee.get_inner_expression();
    loop {
        match at {
            Expression::Identifier(name) => {
                names.push(name.name.as_str());
                return Some((names, arguments));
            }
            Expression::CallExpression(call) => {
                arguments = Some(call.arguments.as_slice());
                at = call.callee.get_inner_expression();
            }
            // it.each`n ..`("a", ..)
            Expression::TaggedTemplateExpression(rows) => at = rows.tag.get_inner_expression(),
            at_member => {
                let member = at_member.as_member_expression()?;
                names.push(member.static_property_name()?);
                at = member.object().get_inner_expression();
            }
        }
    }
}

/// Matchers that look at a function without calling it. `toThrow` and one a
/// project adds may call it.
const LOOKS: [&str; 19] = [
    "a",
    "an",
    "eq",
    "eql",
    "equal",
    "instanceOf",
    "instanceof",
    "toBe",
    "toBeDefined",
    "toBeFunction",
    "toBeInstanceOf",
    "toBeNull",
    "toBeTruthy",
    "toBeTypeOf",
    "toBeUndefined",
    "toEqual",
    "toHaveLength",
    "toHaveProperty",
    "toStrictEqual",
];

/// Words between `expect(..)` and the matcher that change none of that.
const LINKS: [&str; 7] = ["be", "been", "have", "is", "not", "soft", "to"];

/// Parts of the names that assertions and helpers around them go by.
const ASSERTS: [&str; 5] = ["expect", "assert", "should", "check", "verify"];

/// Parts of the names a test that looks for an error uses, or fails by
/// itself with: `toThrow`, `rejects`, `RangeError`. A `throw` statement and a
/// `catch` clause go by their keywords.
const ERRORS: [&str; 6] = ["throw", "reject", "error", "catch", "fail", "status"];

/// Whether `names` is a suite or a hook that runs before the tests:
/// `describe.each(rows)(..)`, `test.beforeEach(..)`.
fn starts_functions(names: &[&str]) -> bool {
    match names {
        ["beforeEach" | "beforeAll" | "before", rest @ ..] => {
            matches!(rest, [] | ["it" | "test"])
        }
        [.., "describe" | "suite" | "context"] | [.., "describe", "it" | "test"] => true,
        _ => false,
    }
}

/// Whether `body` is a function that a test named by `names` runs, and then
/// whether the runner hands it something. `test.describe(..)` is a suite and
/// `test.before(..)` a hook.
fn test_body_kind(names: &[&str], body: &Argument<'_>) -> Option<bool> {
    let [how @ .., "it" | "test" | "specify"] = names else {
        return None;
    };
    let is_test = |name: &&str| {
        matches!(
            *name,
            "concurrent"
                | "each"
                | "extend"
                | "failing"
                | "fails"
                | "for"
                | "only"
                | "runIf"
                | "sequential"
                | "serial"
                | "skipIf"
                | "slow"
        )
    };
    if !how.iter().all(is_test) {
        return None;
    }
    let (params, _) = function_of(body)?;
    // `each` hands over a row of its table, nothing to assert with, and `for`
    // a row and then the context.
    let rows = usize::from(how.contains(&"for"));
    Some(!how.contains(&"each") && (params.items.len() > rows || params.rest.is_some()))
}

fn function_of<'e, 'a>(
    argument: &'e Argument<'a>,
) -> Option<(&'e FormalParameters<'a>, &'e FunctionBody<'a>)> {
    match argument {
        Argument::ArrowFunctionExpression(arrow) => Some((&arrow.params, &arrow.body)),
        Argument::FunctionExpression(function) => {
            Some((&function.params, function.body.as_deref()?))
        }
        _ => None,
    }
}

/// A test or suite that never runs: `it.skip(..)`, `xdescribe(..)`,
/// `it("a", { skip: true }, ..)`, `it("a", (t) => { t.skip(); .. })`.
/// `it.skipIf(..)` may run.
fn never_runs(names: &[&str], call: &CallExpression<'_>) -> bool {
    let off = |name: &str| matches!(name, "skip" | "todo");
    match names {
        [.., "xit" | "xtest" | "xdescribe" | "xspecify" | "xcontext"] => return true,
        [
            chain @ ..,
            "it" | "test" | "describe" | "suite" | "specify" | "context",
        ] => {
            if chain.iter().any(|name| off(name)) {
                return true;
            }
        }
        _ => return false,
    }
    call.arguments.iter().any(|argument| {
        if let Argument::ObjectExpression(options) = argument {
            return options.properties.iter().any(|property| {
                matches!(property, ObjectPropertyKind::ObjectProperty(property)
                if property.key.static_name().is_some_and(|key| off(&key))
                    && match &property.value {
                        Expression::BooleanLiteral(value) => value.value,
                        value => matches!(value, Expression::StringLiteral(_)),
                    })
            });
        }
        let Some((params, body)) = function_of(argument) else {
            return false;
        };
        // `t.skip()` first, on what the runner hands over. `it.todo(..)`
        // first in a suite says nothing about the suite, and
        // `t.skip(condition)` may go on.
        let context = params
            .items
            .first()
            .and_then(|first| first.pattern.get_binding_identifier());
        let Some(Statement::ExpressionStatement(first)) = body.statements.first() else {
            return false;
        };
        let Expression::CallExpression(first) = &first.expression else {
            return false;
        };
        matches!(
            first.arguments.as_slice(),
            [] | [Argument::StringLiteral(_)]
        ) && first.callee.as_member_expression().is_some_and(|member| {
            member.static_property_name().is_some_and(off)
                && match member.object() {
                    Expression::ThisExpression(_) => true,
                    Expression::Identifier(object) => {
                        context.is_some_and(|context| context.name == object.name)
                    }
                    _ => false,
                }
        })
    })
}

/// Types are no use of a value.
impl Uses {
    fn read_call<'a>(&mut self, call: &CallExpression<'a>) {
        if matches!(call.callee, Expression::Super(_)) {
            self.property(&format!("super.{CONSTRUCTOR}"), true);
        }
        let Some((names, arguments)) = callee_chain(&call.callee) else {
            walk::walk_call_expression(self, call);
            return;
        };
        if never_runs(&names, call) || matches!(names.last(), Some(&"expectTypeOf" | &"assertType"))
        {
            return;
        }
        let is_test = |argument: &Argument<'a>| test_body_kind(&names, argument).is_some();
        if call.arguments.iter().any(is_test) {
            self.visit_expression(&call.callee);
            for argument in &call.arguments {
                match test_body_kind(&names, argument) {
                    Some(handed) => {
                        self.test_body(names.last().copied().unwrap_or_default(), argument, handed)
                    }
                    None => self.visit_argument(argument),
                }
            }
            return;
        }
        if self.looks(&names, call, arguments) {
            return;
        }
        if let Some(root) = names.last() {
            self.called(root);
            self.start(root, (names.len() > 1).then(|| names[0]));
        }
        // `run().then(use, (error) => ..)`, `Promise.allSettled([run()])`.
        if matches!(names.first(), Some(&"allSettled"))
            || matches!(names.first(), Some(&"then")) && call.arguments.len() > 1
        {
            self.property("catch", true);
        }
        if let (
            ["spyOn" | "replaceProperty" | "stub", ..]
            | ["method", "mock", ..]
            | ["replace", "sinon"],
            [_, name, ..],
        ) = (names.as_slice(), call.arguments.as_slice())
        {
            self.spied.insert(match name {
                Argument::StringLiteral(name) => name.value.to_string(),
                _ => "*".to_string(),
            });
        }
        // The keys of an object, not what stands behind them.
        if let (["keys" | "getOwnPropertyNames", "Object"], [Argument::Identifier(name)]) =
            (names.as_slice(), call.arguments.as_slice())
        {
            self.use_name(name.name.as_str(), false, true);
            return;
        }
        if matches!(names.first(), Some(&"createElement"))
            && let Some(component) = call.arguments.first().and_then(Argument::as_expression)
        {
            self.renders(component);
        }
        let given = names_in(&call.arguments);
        if let [callee] = names.as_slice() {
            let callee = callee.to_string();
            self.passes
                .extend(given.into_iter().map(|name| (callee.clone(), name)));
        } else {
            self.given = given;
        }
        if starts_functions(&names) {
            self.visit_expression(&call.callee);
            let around = self.hook;
            self.hook |= names[0].starts_with("before");
            self.started_arguments(&call.arguments);
            self.hook = around;
            return;
        }
        walk::walk_call_expression(self, call);
    }
}

impl<'a> Visit<'a> for Uses {
    fn visit_identifier_reference(&mut self, name: &IdentifierReference<'a>) {
        self.use_name(name.name.as_str(), true, true);
    }

    fn visit_arguments(&mut self, arguments: &oxc_allocator::Vec<'a, Argument<'a>>) {
        for argument in arguments {
            self.visit_argument(argument);
        }
    }

    /// `attempt(() => run(n))`, `fromThrowable(run)`, `app.get("/", (c) => ..)`.
    fn visit_argument(&mut self, argument: &Argument<'a>) {
        let hands = !self.in_throw
            && matches!(
                argument,
                Argument::Identifier(_)
                    | Argument::ArrowFunctionExpression(_)
                    | Argument::FunctionExpression(_)
            );
        let around = self.handed;
        self.handed |= hands;
        walk::walk_argument(self, argument);
        self.handed = around;
    }

    /// `seen = persist(1)`: a later test may read it.
    fn visit_assignment_expression(&mut self, assignment: &AssignmentExpression<'a>) {
        walk::walk_assignment_expression(self, assignment);
        let set = uses_of(|uses| uses.visit_assignment_target(&assignment.left));
        let mut names: Vec<String> = set.names.into_keys().collect();
        if !set.this.is_empty() {
            names.push("this".to_string());
        }
        self.makes(names, &assignment.right);
        // `service.save = vi.fn()`
        let stands_in = match assignment.right.get_inner_expression() {
            Expression::CallExpression(call) => {
                callee_chain(&call.callee).is_some_and(|(names, _)| {
                    matches!(names.last(), Some(&"jest" | &"mock" | &"sinon" | &"vi"))
                })
            }
            value => is_function(value),
        };
        if stands_in
            && let Some(target) = assignment.left.as_member_expression()
            && let Some(name) = target.static_property_name()
        {
            self.spied.insert(name.to_string());
        }
        if let AssignmentTarget::AssignmentTargetIdentifier(name) = &assignment.left {
            self.called(name.name.as_str());
        }
    }

    fn visit_new_expression(&mut self, new: &NewExpression<'a>) {
        self.use_member(CONSTRUCTOR, root_of(&new.callee), true);
        if let Expression::Identifier(class) = &new.callee {
            self.start(class.name.as_str(), Some(CONSTRUCTOR));
        }
        walk::walk_new_expression(self, new);
    }

    fn visit_call_expression(&mut self, call: &CallExpression<'a>) {
        let before = self.tests.len();
        self.read_call(call);
        // `describeMatrix("utils", (t, { it }) => ..)` hands out the runner.
        let names = callee_chain(&call.callee).map(|(names, _)| names);
        if let Some(helper) = names.as_ref().and_then(|names| names.last()) {
            let tests = self.tests.iter_mut().skip(before);
            for test in tests.filter(|test| test.runner == UNKNOWN) {
                test.runner = helper.to_string();
            }
        }
    }

    fn visit_throw_statement(&mut self, throw: &ThrowStatement<'a>) {
        self.property("throw", true);
        let around = std::mem::replace(&mut self.in_throw, true);
        walk::walk_throw_statement(self, throw);
        self.in_throw = around;
    }

    fn visit_catch_clause(&mut self, clause: &CatchClause<'a>) {
        self.property("catch", true);
        walk::walk_catch_clause(self, clause);
    }

    /// `typeof check` looks at a function without running it.
    fn visit_unary_expression(&mut self, unary: &UnaryExpression<'a>) {
        match looked(&unary.argument) {
            Some((name, members)) if unary.operator == UnaryOperator::Typeof => {
                // `typeof this.ready` runs a getter.
                if name == "this" || members.len() > 1 {
                    self.look((name, members), false);
                }
            }
            _ => walk::walk_unary_expression(self, unary),
        }
    }

    fn visit_function(&mut self, function: &Function<'a>, flags: ScopeFlags) {
        if let Some(name) = function.id.as_ref().filter(|_| function.is_declaration()) {
            self.bound.insert(name.name.to_string());
            let mut from = Made::default();
            walk::walk_function(&mut from, function, flags);
            self.made.push((name.name.to_string(), from.0));
            if self.suite {
                let throws = only_throws(function.body.as_deref());
                self.read_helper(name.name.as_str(), throws, |uses| {
                    uses.visit_function(function, flags);
                });
                return;
            }
        }
        self.read_function(function.span.start, |uses| {
            walk::walk_function(uses, function, flags);
        });
    }

    fn visit_arrow_function_expression(&mut self, arrow: &ArrowFunctionExpression<'a>) {
        self.read_function(arrow.span.start, |uses| {
            walk::walk_arrow_function_expression(uses, arrow);
        });
    }

    fn visit_block_statement(&mut self, block: &BlockStatement<'a>) {
        self.read_scope(block.span.start, |uses| {
            walk::walk_block_statement(uses, block);
        });
    }

    /// `class Fake extends Service {}` in a suite.
    fn visit_class(&mut self, class: &Class<'a>) {
        if let (Some(name), Some(parent)) = (&class.id, &class.super_class) {
            self.makes([name.name.to_string()], parent);
        }
        walk::walk_class(self, class);
    }

    fn visit_for_of_statement(&mut self, each: &ForOfStatement<'a>) {
        self.read_scope(each.span.start, |uses| {
            uses.visit_for_statement_left(&each.left);
            uses.unknown = uses.bound.clone();
            uses.visit_expression(&each.right);
            uses.visit_statement(&each.body);
        });
    }

    fn visit_formal_parameters(&mut self, parameters: &FormalParameters<'a>) {
        walk::walk_formal_parameters(self, parameters);
        for parameter in &parameters.items {
            let names = parameter.pattern.get_binding_identifiers();
            let names = names.iter().map(|name| name.name.to_string());
            self.unknown.extend(names);
        }
    }

    fn visit_variable_declarator(&mut self, declarator: &VariableDeclarator<'a>) {
        if let Some(value) = &declarator.init {
            // `const r = width(1)` in a suite is the related-test graph's to
            // read, as at top level.
            let around = self.idle;
            self.idle |= !self.hook;
            let function = matches!(
                value,
                Expression::ArrowFunctionExpression(_) | Expression::FunctionExpression(_)
            );
            match &declarator.id {
                BindingPattern::BindingIdentifier(name) if function && self.suite => {
                    self.read_helper(name.name.as_str(), false, |uses| {
                        uses.visit_expression(value);
                    });
                }
                _ => self.visit_expression(value),
            }
            self.idle = around;
            let names = declarator.id.get_binding_identifiers();
            self.makes(names.iter().map(|name| name.name.to_string()), value);
            self.source = Some(root_of(value));
        }
        self.visit_binding_pattern(&declarator.id);
        self.source = None;
    }

    fn visit_binding_identifier(&mut self, name: &BindingIdentifier<'a>) {
        self.bound.insert(name.name.to_string());
    }

    fn visit_member_expression(&mut self, member: &MemberExpression<'a>) {
        let private = match member {
            MemberExpression::PrivateFieldExpression(at) => Some(format!("#{}", at.field.name)),
            _ => None,
        };
        let property = member.static_property_name().or(private.as_deref());
        // `expect(f).to.exist`, `expect(f).to.be.ok`.
        if property.is_some_and(|name| {
            matches!(name, "exist" | "function" | "null" | "ok" | "undefined") || of_mock(name)
        }) && let Some((names, Some([first, ..]))) = callee_chain(member.object())
            && let [between @ .., "expect"] = names.as_slice()
            && between.iter().all(|name| LINKS.contains(name))
            && let Some(target) = first.as_expression().and_then(looked)
        {
            self.use_name("expect", false, false);
            self.look(target, false);
            return;
        }
        // `repo.save.mockReturnValue(1)`, `repo.save.calledOnce`.
        if property.is_some_and(of_mock)
            && let Some(target) = looked(member.object()).filter(|(_, of)| !of.is_empty())
        {
            self.look(target, false);
            return;
        }
        if let Some(name) = property {
            self.use_member(name, root_of(member.object()), true);
            if matches!(member.object(), Expression::Super(_)) {
                self.property(&format!("super.{name}"), true);
            }
            // Only the class itself reads `other.#a`.
            if private.is_some() || matches!(member.object(), Expression::ThisExpression(_)) {
                self.this.insert(name.to_string());
            }
        }
        match (member.object(), member) {
            (Expression::Identifier(object), MemberExpression::ComputedMemberExpression(at)) => {
                self.use_name(object.name.as_str(), false, true);
                self.visit_expression(&at.expression);
            }
            (Expression::Identifier(object), _) => {
                let run = !matches!(property, Some("length" | "name"));
                self.use_name(object.name.as_str(), false, run);
            }
            _ => walk::walk_member_expression(self, member),
        }
    }

    fn visit_jsx_element(&mut self, element: &JSXElement<'a>) {
        self.property(JSX, true);
        let (root, path) = match &element.opening_element.name {
            JSXElementName::IdentifierReference(name) => (Some(&**name), String::new()),
            JSXElementName::MemberExpression(member) => {
                let mut path = member.property.name.to_string();
                let mut at = &member.object;
                while let JSXMemberExpressionObject::MemberExpression(member) = at {
                    path = format!("{}.{path}", member.property.name);
                    at = &member.object;
                }
                (member.get_identifier(), path)
            }
            _ => (None, String::new()),
        };
        if let Some(root) = root {
            let root = (root.name.to_string(), Vec::new(), false);
            self.use_member(&format!("{path}{RENDERED}"), root, true);
        }
        walk::walk_jsx_element(self, element);
    }

    fn visit_jsx_fragment(&mut self, fragment: &JSXFragment<'a>) {
        self.property(JSX, true);
        walk::walk_jsx_fragment(self, fragment);
    }

    fn visit_jsx_member_expression(&mut self, member: &JSXMemberExpression<'a>) {
        let root = member.get_identifier().map(|name| name.name.to_string());
        let root = (root.unwrap_or_default(), Vec::new(), false);
        self.use_member(member.property.name.as_str(), root, true);
        walk::walk_jsx_member_expression(self, member);
    }

    /// `const { a } = utils` reads `a`.
    fn visit_binding_property(&mut self, property: &BindingProperty<'a>) {
        if let Some(name) = property.key.static_name() {
            let root = self.source.clone();
            self.use_member(
                &name,
                root.unwrap_or((UNKNOWN.to_string(), Vec::new(), false)),
                true,
            );
        }
        walk::walk_binding_property(self, property);
    }

    fn visit_ts_type(&mut self, _: &TSType<'a>) {}
}

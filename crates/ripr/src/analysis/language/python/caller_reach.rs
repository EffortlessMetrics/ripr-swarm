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

use super::module_constants::{
    visit_exprs_in_statements, visit_statement_exprs, visit_statements, visit_statements_while,
    walk_expr,
};
use super::module_parse::parse_module_shared;
use super::owners_tests::import_source_module;
use super::related_tests::owner_module_paths;
use super::source_utils::{is_test_file, normalized_path};
use super::{PythonOwner, PythonTest};
use rustpython_parser::ast::{self, Expr, Mod, Ranged, Stmt};
use rustpython_parser::text_size::TextSize;
use std::cell::{Cell, RefCell};
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet, VecDeque};
use std::path::{Path, PathBuf};
use std::rc::Rc;

/// Definitions followed for one changed function and for all of them, and files
/// read for all of them. Past any of these the finding keeps `no_static_path`.
const MAX_PLACES: usize = 4_000;
const MAX_RUN_PLACES: usize = 12_000;
const MAX_MODULES: usize = 1_500;
/// The same bounds for the reading of a class and of the calls of a method
/// name apart (#21884), which has a count of its own, and how many
/// definitions that call the name are followed to a test.
const MAX_APART_PLACES: usize = 12_000;
const MAX_METHOD_CALLERS: usize = 24;
/// How many methods on the way to an owner are read apart from their class.
const MAX_APART_METHODS: usize = 8;
/// The methods passed that the second reading looks through for those behind a
/// lookup (#23809).
const MAX_LOOKUP_METHODS: usize = 64;

/// The test file and the name it uses.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct CallerReach {
    pub(super) caller: String,
    pub(super) test_file: PathBuf,
    /// Set where the test's code leads to a class on the way and, apart from
    /// that, to a call of one of its methods' names on some object (#21884).
    pub(super) apart: Option<Apart>,
    /// Set where the way there runs through a call of what
    /// `getattr(self, name)` gives, with a name worked out at run time
    /// (#23809).
    pub(super) by_lookup: bool,
}

/// A class that tested code names, and a call of a method's name that nothing
/// ties to it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct Apart {
    pub(super) class: String,
    pub(super) method: String,
    /// The definition or test file that calls the name.
    pub(super) called_in: String,
}

/// What one file defines, imports and uses, by name only.
#[derive(Debug, Default)]
struct ModuleNames {
    definitions: Vec<Defined>,
    /// The definitions that mention a name, by their index.
    touching: HashMap<String, Vec<usize>>,
    /// What the other top-level statements use.
    loose: Uses,
    /// Imports anywhere in the file. One inside a function has a spelling of
    /// its own, which only the uses of that function hold.
    imports: Vec<Imported>,
}

/// One top-level definition and the names its code uses.
#[derive(Debug, Default)]
struct Defined {
    name: String,
    uses: Uses,
    /// What each method of a class uses.
    members: Vec<(String, Uses)>,
    /// The classes it extends, whose methods it has too: `Base` or
    /// `module.Base`.
    extends: Vec<String>,
    /// The name tests ask for it by, when it is a pytest fixture.
    fixture: Option<String>,
    /// pytest runs the fixture for every test it serves.
    autouse: bool,
    /// The fixtures a test class defines in place of others.
    own_fixtures: BTreeSet<String>,
    /// A function without decorators runs only where it is called.
    plain: bool,
}

#[derive(Debug, Default)]
struct Uses {
    names: BTreeSet<String>,
    /// Names used as a value of their own, not only as `name.attribute`.
    bare: BTreeSet<String>,
    /// Attribute names read on a local name or on what an expression gives.
    attributes: BTreeSet<String>,
    /// The other attributes, with the name or dotted path they are read on.
    reads: BTreeSet<(String, String)>,
    /// Attributes read on `self` or `cls`.
    own: BTreeSet<String>,
    /// `getattr(self, name)(..)` with a name worked out at run time, or a
    /// local bound to such a lookup and called: a method of the object may be
    /// the one run (#23809). Each is the written start and end of the name
    /// (`"_on_" + kind` starts `_on_`), both empty where none is written.
    own_by_text: BTreeSet<(String, String)>,
    /// Of `attributes`, those called on something other than `self` or `cls`.
    others: BTreeSet<String>,
    /// Of `reads`, those that are called.
    called: BTreeSet<(String, String)>,
    /// Of `names` and `reads`, those used for more than a type: not only in a
    /// return or variable annotation or as what `isinstance` checks against.
    valued: BTreeSet<String>,
    valued_reads: BTreeSet<(String, String)>,
    /// Parameters of the fixtures here, and what `usefixtures(..)` names.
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

/// The name `getattr(self, name)` or `getattr(cls, name)` asks for.
fn own_lookup(call: &ast::ExprCall) -> Option<&Expr> {
    let lookup = matches!(call.func.as_ref(), Expr::Name(name) if name.id.as_str() == "getattr");
    let on_own = matches!(call.args.first(), Some(Expr::Name(base))
        if matches!(base.id.as_str(), "self" | "cls"));
    call.args.get(1).filter(|_| lookup && on_own)
}

/// Such a lookup by a name that is not written out: the start and the end
/// of the name that are.
fn by_text_lookup(call: &ast::ExprCall) -> Option<(String, String)> {
    let name = own_lookup(call).filter(|name| string_literal(name).is_none())?;
    let (start, end) = super::same_class_callees::one_slot_name(name).unwrap_or_default();
    // A part that still holds a slot of its own (`"on_%s_%s"`) is not
    // written text.
    let written = |part: String| {
        if part.contains(['%', '{', '}']) {
            String::new()
        } else {
            part
        }
    };
    Some((written(start), written(end)))
}

/// Whether a name with that start and end may be `member`. What stands
/// between them may be empty (`"render" + suffix`). Python keeps a `__name`
/// method under `_Class__name`, so only a start that cannot open such a name
/// rules one out.
fn may_name(lookups: &BTreeSet<(String, String)>, member: &str) -> bool {
    lookups.iter().any(|(start, end)| {
        if member.starts_with("__") {
            return start.is_empty() || start.starts_with('_');
        }
        member.len() >= start.len() + end.len()
            && member.starts_with(start)
            && member.ends_with(end)
    })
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

/// Fixture names, each with the classes of the tests that ask for it; `""` for
/// a test outside a class.
type Requests<'a> = BTreeMap<&'a str, BTreeSet<&'a str>>;

/// Each place with the one it was reached from, and whether one object runs
/// both.
type Seen = HashMap<Place, Option<(Place, bool)>>;

/// The reading for one run. Nothing is read before the first owner asks.
pub(super) struct CallerReachIndex<'a> {
    sources: &'a HashMap<PathBuf, String>,
    /// Test files with a test that asserts something, and what those tests
    /// take from fixtures.
    asserting: BTreeMap<PathBuf, Requests<'a>>,
    /// Qualified names of the tests that never run, and of the classes that
    /// have only such tests.
    idle: HashSet<(&'a Path, &'a str)>,
    /// Dotted module path to its file.
    modules: HashMap<String, &'a PathBuf>,
    /// Dotted module path to the files that import from it.
    importers: HashMap<String, Vec<&'a PathBuf>>,
    /// Files that define pytest fixtures.
    fixture_files: Vec<&'a PathBuf>,
    /// The `conftest.py` files that mention a patch or a mock.
    conftests: Vec<&'a PathBuf>,
    read: RefCell<HashMap<PathBuf, Rc<ModuleNames>>>,
    /// What the searches remember and count: one for the reading that follows
    /// only uses it can name, one for the reading that also follows a lookup
    /// of a method by a name worked out at run time (#23809). The second is
    /// asked only where the first finds nothing, and shares no bound or memo
    /// with it, so it cannot take an answer from the first.
    lanes: [Lane; 2],
    /// Which of the two is being read.
    by_text: Cell<bool>,
    /// Whether any file has such a lookup at all.
    any_lookup: bool,
    /// The methods that use another only through such a lookup, each with the
    /// class and name of the methods it may run.
    by_name: RefCell<HashMap<Place, HashSet<(String, String)>>>,
}

/// The memo and the counts of one reading.
#[derive(Default)]
struct Lane {
    /// Places that an earlier search followed to the end without a test, with
    /// the places that use each: a later search passes over them unread.
    dead_ends: RefCell<HashMap<Place, Rc<Using>>>,
    /// Places followed so far, for all owners.
    followed: Cell<usize>,
    /// Places followed for classes and method names read apart.
    followed_apart: Cell<usize>,
    /// Dead ends passed over for the methods behind them.
    passed_over: Cell<usize>,
    /// The test files that lead to a class or to a caller of a method's name,
    /// with what they use.
    class_tests: RefCell<HashMap<ClassKey, ClassTests>>,
    /// The files this reading has asked for, at most [`MAX_MODULES`]: what
    /// the other reading reads takes nothing from this one's bound.
    admitted: RefCell<HashSet<PathBuf>>,
}

/// The places that use one, each with whether the same object runs both.
type Using = Vec<(Place, bool)>;

/// A method passed on the way to the owner without a test.
struct Passed {
    place: Place,
    /// The methods the same object runs from there to the owner.
    own: BTreeSet<String>,
    /// The place and every one after it, to the owner.
    way: Vec<Place>,
}

/// A place to start from, and the methods a class on the way must not replace.
type ClassKey = (Place, Vec<String>);

/// Test files with what each uses; `None` past a bound.
type ClassTests = Option<Rc<BTreeMap<PathBuf, String>>>;

impl<'a> CallerReachIndex<'a> {
    pub(super) fn new(sources: &'a HashMap<PathBuf, String>, tests: &'a [PythonTest]) -> Self {
        let mut asserting: BTreeMap<PathBuf, Requests<'a>> = BTreeMap::new();
        let (mut running, mut idle) = (HashSet::new(), HashSet::new());
        for test in tests.iter().filter(|test| !test.doctest_example) {
            let named = (test.file.as_path(), test.qualified_name.as_str());
            let class = test.qualified_name.split_once('.').map(|it| it.0);
            let of_class = class.map(|class| (test.file.as_path(), class));
            if super::test_activation::never_runs(test).is_some() {
                idle.extend([named].into_iter().chain(of_class));
                continue;
            }
            running.extend([named].into_iter().chain(of_class));
            if test.assertions.is_empty() {
                continue;
            }
            let requests = asserting.entry(test.file.clone()).or_default();
            // `parametrize` supplies a parameter in place of its fixture.
            for name in test.fixtures.iter().filter(|name| {
                !test.direct_parametrized.contains(name) || test.unsettled_indirect.contains(name)
            }) {
                requests
                    .entry(name.as_str())
                    .or_default()
                    .insert(class.unwrap_or_default());
            }
        }
        // Of two tests with one name the later runs.
        idle.retain(|named| !running.contains(named));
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
            idle,
            modules,
            importers,
            fixture_files,
            conftests: sources
                .iter()
                .filter(|(file, source)| {
                    file.file_name().is_some_and(|name| name == "conftest.py")
                        && (source.contains("patch") || source.contains("mock"))
                })
                .map(|(file, _)| file)
                .collect(),
            read: RefCell::default(),
            lanes: Default::default(),
            by_text: Cell::new(false),
            any_lookup: sources.values().any(|source| source.contains("getattr(")),
            by_name: RefCell::default(),
        }
    }

    /// How many of the methods passed on the way are kept for the reading
    /// apart: the nearest, and for the second reading the nearest of those
    /// behind a lookup.
    fn near(&self) -> usize {
        if self.by_text.get() {
            MAX_LOOKUP_METHODS
        } else {
            MAX_APART_METHODS
        }
    }

    fn lane(&self) -> &Lane {
        &self.lanes[usize::from(self.by_text.get())]
    }

    fn module(&self, file: &Path) -> Option<Rc<ModuleNames>> {
        {
            let mut admitted = self.lane().admitted.borrow_mut();
            if !admitted.contains(file) {
                if admitted.len() >= MAX_MODULES {
                    return None;
                }
                admitted.insert(file.to_path_buf());
            }
        }
        if let Some(known) = self.read.borrow().get(file) {
            return Some(Rc::clone(known));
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

    /// The nearest test file that uses something whose code leads to `owner`;
    /// for a method no such code names with its class, a test file that leads
    /// to both apart.
    pub(super) fn reach(&self, owner: &PythonOwner) -> Option<CallerReach> {
        self.by_text.set(false);
        if let Some(found) = self.reach_in_lane(owner) {
            return Some(found);
        }
        if !self.any_lookup {
            return None;
        }
        self.by_text.set(true);
        let found = self.reach_in_lane(owner);
        self.by_text.set(false);
        found
    }

    /// Whether a way, from the place a test uses back to the owner, has a
    /// step that only a lookup by name makes. The second reading says nothing
    /// for a way without one: the first reading stopped short of it at a
    /// bound, and the finding would name a lookup that is not there.
    fn through_lookup(&self, way: &[Place]) -> bool {
        let by_name = self.by_name.borrow();
        way.iter().enumerate().any(|(at, user)| {
            by_name.get(user).is_some_and(|runs| {
                way[at + 1..].iter().any(|used| {
                    runs.iter().any(|(class, member)| {
                        used.name == *class && used.member.as_deref() == Some(member.as_str())
                    })
                })
            })
        })
    }

    fn reach_in_lane(&self, owner: &PythonOwner) -> Option<CallerReach> {
        let mut methods = Vec::new();
        if let Some(found) = self.reach_together(owner, &mut methods) {
            return Some(found);
        }
        // Python runs a dunder method through syntax, which has a limit of its
        // own to name.
        if !owner.class_path.is_empty()
            && owner
                .qualified_name
                .rsplit('.')
                .next()
                .is_some_and(is_dunder)
        {
            return None;
        }
        for passed in methods.iter().take(MAX_APART_METHODS) {
            if self.by_text.get() && !self.through_lookup(&passed.way) {
                continue;
            }
            match self.reach_apart(passed) {
                Ok(Some(found)) => return Some(found),
                Ok(None) => {}
                // Past a bound nothing more is read.
                Err(()) => return None,
            }
        }
        None
    }

    /// A method on the way to the owner (or the owner itself) whose class one
    /// piece of tested code names and whose name another calls on some object
    /// (#21884): `def parse(): return Result()` and `parse().search("dot")`.
    /// Nothing shows the object is of the class, so this says less than
    /// [`Self::reach_together`], and only that ripr cannot tell. `Err` past a
    /// bound. A subclass that replaces a method the same object runs from there
    /// to the owner does not lead to it, nor does a test file that patches a
    /// name on that way.
    fn reach_apart(&self, passed: &Passed) -> Result<Option<CallerReach>, ()> {
        let (method, own) = (&passed.place, &passed.own);
        let (class, Some(member)) = (method.name.as_str(), method.member.as_deref()) else {
            return Ok(None);
        };
        let class_tests = self.tests_of_class(&method.file, class, own).ok_or(())?;
        if class_tests.is_empty() {
            return Ok(None);
        }
        let found = |test_file: &Path, called_in: String| {
            Some(CallerReach {
                caller: class_tests.get(test_file)?.clone(),
                test_file: test_file.to_path_buf(),
                apart: Some(Apart {
                    class: written(class).to_string(),
                    method: member.to_string(),
                    called_in,
                }),
                by_lookup: self.by_text.get(),
            })
        };
        // A test file that calls the name itself.
        let dotted = format!(".{member}");
        for test_file in class_tests.keys() {
            let calls = self
                .sources
                .get(test_file)
                .is_some_and(|source| source.contains(&dotted))
                && !self.patches_on_the_way(test_file, &passed.way)
                && self.module(test_file).is_some_and(|module| {
                    let reads = |uses: &Uses| self.calls_on_some_object(&module, uses, member);
                    reads(&module.loose)
                        || module.definitions.iter().any(|defined| {
                            (reads(&defined.uses) && !self.is_idle(test_file, defined))
                                || defined.members.iter().any(|(key, uses)| {
                                    reads(uses) && !self.never_runs(test_file, defined, key)
                                })
                        })
                });
            if calls {
                return Ok(found(test_file, normalized_path(test_file)));
            }
        }
        // Code elsewhere that calls the name, followed to one of those files.
        let mut files: Vec<&PathBuf> = self
            .sources
            .iter()
            .filter(|(file, source)| !is_test_file(file) && source.contains(&dotted))
            .map(|(file, _)| file)
            .collect();
        files.sort();
        let mut callers = Vec::new();
        for file in files {
            let module = self.module(file).ok_or(())?;
            for defined in &module.definitions {
                if self.calls_on_some_object(&module, &defined.uses, member) {
                    callers.push((file, defined.name.clone(), None));
                }
                for (key, uses) in &defined.members {
                    // The method's own body is not a call from outside.
                    let itself =
                        file == &method.file && defined.name == class && key.as_str() == member;
                    if !itself && self.calls_on_some_object(&module, uses, member) {
                        callers.push((file, defined.name.clone(), Some(key.clone())));
                    }
                }
            }
            if callers.len() > MAX_METHOD_CALLERS {
                return Ok(None);
            }
        }
        for (file, name, key) in callers {
            let called_in = match &key {
                Some(key) => format!("{name}.{key}"),
                None => name.clone(),
            };
            let start = Place {
                file: file.clone(),
                name,
                member: key.filter(|key| !is_dunder(key)),
                owner: false,
            };
            let tests = self.tests_of(start, &BTreeSet::new()).ok_or(())?;
            let both = |file: &&PathBuf| {
                class_tests.contains_key(*file) && !self.patches_on_the_way(file, &passed.way)
            };
            if let Some(test_file) = tests.keys().find(both) {
                return Ok(found(test_file, called_in));
            }
        }
        Ok(None)
    }

    /// The test files whose code leads to something that names `class`.
    fn tests_of_class(&self, file: &Path, class: &str, own: &BTreeSet<String>) -> ClassTests {
        let start = Place {
            file: file.to_path_buf(),
            name: class.to_string(),
            member: None,
            owner: false,
        };
        self.tests_of(start, own)
    }

    /// [`Self::tests_from`], read once per place and set of methods a class
    /// on the way must not replace: every changed function behind the same
    /// method asks again.
    fn tests_of(&self, start: Place, own: &BTreeSet<String>) -> ClassTests {
        let key = (start.clone(), own.iter().cloned().collect());
        if let Some(known) = self.lane().class_tests.borrow().get(&key) {
            return known.clone();
        }
        let tests = self.tests_from(start, own).map(Rc::new);
        self.lane()
            .class_tests
            .borrow_mut()
            .insert(key, tests.clone());
        tests
    }

    /// Every test file that uses something whose code leads to `start`, with
    /// what it uses. `None` past a bound. A class on the way that replaces one
    /// of `carried` is not followed.
    fn tests_from(
        &self,
        start: Place,
        carried: &BTreeSet<String>,
    ) -> Option<BTreeMap<PathBuf, String>> {
        let mut tests = BTreeMap::new();
        let mut seen: Seen = HashMap::from([(start.clone(), None)]);
        let mut queue = VecDeque::from([start]);
        while let Some(place) = queue.pop_front() {
            if self.lane().dead_ends.borrow().contains_key(&place) {
                continue;
            }
            if self.lane().followed_apart.get() >= MAX_APART_PLACES {
                return None;
            }
            self.lane()
                .followed_apart
                .set(self.lane().followed_apart.get() + 1);
            let mut own = carried.clone();
            own.extend(place.member.iter().cloned());
            let mut at = seen.get(&place).and_then(Option::as_ref);
            while let Some((from, true)) = at {
                own.extend(from.member.clone());
                at = seen.get(from).and_then(Option::as_ref);
            }
            for next in self.users(&place, &own, true)? {
                match next {
                    User::Test(file, named) => {
                        if self.replaces(&file, &place, &seen) {
                            continue;
                        }
                        tests.entry(file).or_insert_with(|| {
                            named.unwrap_or_else(|| match &place.member {
                                Some(member) => format!("{}.{member}", written(&place.name)),
                                None => written(&place.name).to_string(),
                            })
                        });
                    }
                    User::Place(next, same) => {
                        if !seen.contains_key(&next) {
                            if seen.len() > MAX_PLACES {
                                return None;
                            }
                            seen.insert(next.clone(), Some((place.clone(), same)));
                            queue.push_back(next);
                        }
                    }
                }
            }
        }
        Some(tests)
    }

    /// [`Self::reach`] where each step names what leads on together with its
    /// class. `methods` gets the methods passed on the way when no test is
    /// found and no bound was met.
    fn reach_together(
        &self,
        owner: &PythonOwner,
        methods: &mut Vec<Passed>,
    ) -> Option<CallerReach> {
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
        let mut seen: Seen = HashMap::from([(start.clone(), None)]);
        let mut queue = VecDeque::from([start]);
        let words = path_words(&owner.file);
        // Whether what was found holds however a later search gets here: no
        // test was passed over for a patched name on the way, and no class for
        // a method it replaces.
        let mut settled = true;
        let mut using: HashMap<Place, Using> = HashMap::new();
        // The methods passed, nearest first: the walk is breadth first.
        let mut passed: Vec<Place> = seen
            .keys()
            .filter(|place| place.member.is_some())
            .cloned()
            .collect();
        while let Some(place) = queue.pop_front() {
            // No test is behind it, but a method read apart may be.
            let known = self.lane().dead_ends.borrow().get(&place).cloned();
            if let Some(known) = known {
                // Only the nearest methods are read, and only so much is
                // passed over in one run.
                if passed.len() >= self.near() || self.lane().passed_over.get() >= MAX_APART_PLACES
                {
                    continue;
                }
                // One that nothing uses costs nothing.
                self.lane()
                    .passed_over
                    .set(self.lane().passed_over.get() + usize::from(!known.is_empty()));
                for (next, same) in known.iter() {
                    if !seen.contains_key(next) {
                        if seen.len() > MAX_PLACES {
                            return None;
                        }
                        seen.insert(next.clone(), Some((place.clone(), *same)));
                        passed.extend(next.member.is_some().then(|| next.clone()));
                        queue.push_back(next.clone());
                    }
                }
                continue;
            }
            if self.lane().followed.get() >= MAX_RUN_PLACES {
                return None;
            }
            self.lane().followed.set(self.lane().followed.get() + 1);
            let mut tests = Vec::new();
            // Methods the same object runs on the way: a subclass that replaces
            // one runs its own.
            let mut own: BTreeSet<String> = place.member.iter().cloned().collect();
            let mut at = seen.get(&place).and_then(Option::as_ref);
            while let Some((from, true)) = at {
                own.extend(from.member.clone());
                at = seen.get(from).and_then(Option::as_ref);
            }
            settled &= own.len() <= 1;
            for next in self.users(&place, &own, false)? {
                match next {
                    // A test that names the owner itself is the related-test
                    // graph's to read.
                    User::Test(file, named) => {
                        if place.owner {
                            continue;
                        }
                        if self.replaces(&file, &place, &seen) {
                            settled = false;
                        } else {
                            tests.push((file, named));
                        }
                    }
                    User::Place(next, same) => {
                        using
                            .entry(place.clone())
                            .or_default()
                            .push((next.clone(), same));
                        if !seen.contains_key(&next) {
                            if seen.len() > MAX_PLACES {
                                return None;
                            }
                            seen.insert(next.clone(), Some((place.clone(), same)));
                            passed.extend(next.member.is_some().then(|| next.clone()));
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
                if self.by_text.get() {
                    let mut way = vec![place.clone()];
                    let mut at = seen.get(&place).and_then(Option::as_ref);
                    while let Some((from, _)) = at {
                        way.push(from.clone());
                        at = seen.get(from).and_then(Option::as_ref);
                    }
                    if !self.through_lookup(&way) {
                        // A test is behind this place, so it is no dead end
                        // for an owner that gets here through a lookup.
                        settled = false;
                        continue;
                    }
                }
                return Some(CallerReach {
                    caller: named.unwrap_or_else(|| match &place.member {
                        Some(member) => format!("{}.{member}", written(&place.name)),
                        None => written(&place.name).to_string(),
                    }),
                    test_file,
                    apart: None,
                    by_lookup: self.by_text.get(),
                });
            }
        }
        // The second reading answers only for a method behind a lookup, so
        // the nearest of those are the ones it reads apart.
        let by_text = self.by_text.get();
        let read = passed.iter().take(self.near()).map(|place| {
            let mut own: BTreeSet<String> = place.member.iter().cloned().collect();
            let mut at = seen.get(place).and_then(Option::as_ref);
            while let Some((from, true)) = at {
                own.extend(from.member.clone());
                at = seen.get(from).and_then(Option::as_ref);
            }
            let mut way = vec![place.clone()];
            let mut at = seen.get(place).and_then(Option::as_ref);
            while let Some((from, _)) = at {
                way.push(from.clone());
                at = seen.get(from).and_then(Option::as_ref);
            }
            Passed {
                place: place.clone(),
                own,
                way,
            }
        });
        methods.extend(
            read.filter(|passed| !by_text || self.through_lookup(&passed.way))
                .take(MAX_APART_METHODS),
        );
        if settled {
            let mut dead_ends = self.lane().dead_ends.borrow_mut();
            for place in seen.into_keys().filter(|place| !place.owner) {
                let users = using.remove(&place).unwrap_or_default();
                dead_ends.entry(place).or_insert_with(|| Rc::new(users));
            }
        }
        None
    }

    /// Whether the test file may put something else in place of a name on the
    /// way from a method read apart to the owner, itself or in a `conftest.py`
    /// above it. Nothing ties the test to that way, so any mention beside a
    /// patch counts.
    fn patches_on_the_way(&self, test_file: &Path, way: &[Place]) -> bool {
        let above = self.conftests.iter().copied().filter(|file| {
            file.parent()
                .is_some_and(|folder| test_file.starts_with(folder))
        });
        above
            .chain(self.sources.get_key_value(test_file).map(|(file, _)| file))
            .filter_map(|file| self.sources.get(file))
            .filter(|source| source.contains("patch") || source.contains("mock"))
            .any(|source| {
                let quoted = |name: &str| {
                    ['"', '\''].iter().any(|quote| {
                        source.contains(&format!("{quote}{name}{quote}"))
                            || source.contains(&format!(".{name}{quote}"))
                    })
                };
                way.iter().enumerate().any(|(step, place)| {
                    let name = written(&place.name);
                    let between = step > 0 && step + 1 < way.len();
                    quoted(name)
                        || place.member.as_deref().is_some_and(quoted)
                        || (between && has_word(source, name))
                })
            })
    }

    /// Whether the test file patches a name between it and the owner.
    fn replaces(&self, test_file: &Path, place: &Place, seen: &Seen) -> bool {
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
            if patched(written(&place.name)) || place.member.as_deref().is_some_and(patched) {
                return true;
            }
            at = seen
                .get(place)
                .and_then(Option::as_ref)
                .map(|(from, _)| from);
        }
        false
    }

    /// Everything that uses `place` directly.
    fn users(&self, place: &Place, own: &BTreeSet<String>, valued: bool) -> Option<Vec<User>> {
        let module = self.module(&place.file)?;
        let mut users = Vec::new();
        self.using(
            &module,
            &place.file,
            &Name {
                module: None,
                local: &place.name,
                member: place.member.as_deref(),
                own,
                valued,
            },
            &mut users,
        );
        if place.member.is_none()
            && let Some((fixture, autouse)) = module
                .definitions
                .iter()
                .find(|defined| defined.name == place.name)
                .and_then(|defined| Some((defined.fixture.as_deref()?, defined.autouse)))
        {
            self.requesting((fixture, autouse), &place.file, &mut users)?;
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
                self.importing(file, &dotted, (place, own, valued), &mut users)?;
            }
        }
        Some(users)
    }

    /// What `file` does with `place`, which is in the module `dotted`.
    fn importing(
        &self,
        file: &Path,
        dotted: &str,
        (place, own, valued): (&Place, &BTreeSet<String>, bool),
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
                // `demo.dot`, read off the module object.
                self.using(
                    &module,
                    file,
                    &Name {
                        module: Some(&import.local),
                        local: &place.name,
                        member: place.member.as_deref(),
                        own,
                        valued,
                    },
                    users,
                );
                self.handing_on(&module, file, &import.local, (dotted, &place.name), users);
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
            users.push(User::Place(
                Place {
                    file: file.to_path_buf(),
                    name: local,
                    member: place.member.clone(),
                    owner: place.owner,
                },
                true,
            ));
        }
        Some(())
    }

    /// Definitions that hand the module object `local` on, as a plugin manager
    /// does with its plugins, and do not read `name` off it.
    fn handing_on(
        &self,
        module: &ModuleNames,
        file: &Path,
        local: &str,
        (dotted, name): (&str, &str),
        users: &mut Vec<User>,
    ) {
        let read = (local.to_string(), name.to_string());
        let hands_on = |uses: &Uses| uses.bare.contains(local) && !uses.reads.contains(&read);
        // A test file that only hands the module on does not name `name`.
        self.each_using(
            (module, local),
            file,
            &hands_on,
            &|_| false,
            Some(dotted),
            users,
        );
    }

    /// Definitions of `file` that use one of its names.
    fn using(&self, module: &ModuleNames, file: &Path, name: &Name<'_>, users: &mut Vec<User>) {
        let extended = match name.module {
            Some(module) => format!("{module}.{}", name.local),
            None => name.local.to_string(),
        };
        let read = name
            .module
            .map(|module| (module.to_string(), name.local.to_string()));
        for defined in module.touching(name.local) {
            // `def b(self): self.a()` of the class, and of one that extends it.
            let own = name.module.is_none() && defined.name == name.local;
            let inherits = defined.extends.contains(&extended);
            if inherits && name.replaced_by(defined) {
                continue;
            }
            if inherits && name.member.is_none() {
                users.push(place_in(file, &defined.name, None, true));
            }
            let Some(member) = name.member.filter(|_| own || inherits) else {
                continue;
            };
            let mut runs = inherits && is_run_by_name(member) && !self.is_idle(file, defined);
            for (key, uses) in &defined.members {
                let by_text =
                    self.by_text.get() && !is_dunder(member) && may_name(&uses.own_by_text, member);
                if key != member && (uses.own.contains(member) || by_text) {
                    runs |= is_run_by_name(key) && !self.never_runs(file, defined, key);
                    let user = place_in(file, &defined.name, Some(key), true);
                    if let (User::Place(place, _), false) = (&user, uses.own.contains(member)) {
                        self.by_name
                            .borrow_mut()
                            .entry(place.clone())
                            .or_default()
                            .insert((name.local.to_string(), member.to_string()));
                    }
                    users.push(user);
                }
            }
            if inherits {
                users.push(place_in(file, &defined.name, Some(member), true));
            }
            // A test class that has the method from its base.
            if inherits && runs && self.asserting.contains_key(file) {
                let named = format!("{}.{member}", defined.name);
                users.push(User::Test(file.to_path_buf(), Some(named)));
            }
        }
        let reads = |uses: &Uses| {
            read.as_ref().map_or_else(
                || match name.valued {
                    true => uses.valued.contains(name.local),
                    false => uses.names.contains(name.local),
                },
                |it| match name.valued {
                    true => uses.valued_reads.contains(it),
                    false => uses.reads.contains(it),
                },
            ) && name
                .member
                .is_none_or(|member| self.reads_member(module, uses, member))
        };
        let replaced =
            |defined: &Defined| defined.extends.contains(&extended) && name.replaced_by(defined);
        self.each_using((module, name.local), file, &reads, &replaced, None, users);
    }

    /// Whether a test never runs, or a class that has only such tests; a base
    /// class may bring others.
    fn is_idle(&self, file: &Path, defined: &Defined) -> bool {
        self.idle.contains(&(file, defined.name.as_str()))
            && defined
                .extends
                .iter()
                .all(|base| base.rsplit('.').next() == Some("TestCase"))
    }

    /// Whether the test `key` of the class `defined` never runs.
    fn never_runs(&self, file: &Path, defined: &Defined, key: &str) -> bool {
        self.is_idle(file, defined)
            || self
                .idle
                .contains(&(file, format!("{}.{key}", defined.name).as_str()))
    }

    /// Whether `uses` may read the method `member` off an object: `os.remove`
    /// is not a method where `os` is an imported module.
    fn reads_member(&self, module: &ModuleNames, uses: &Uses, member: &str) -> bool {
        uses.attributes.contains(member) || self.off_a_name(module, &uses.reads, member)
    }

    /// `name.member` among `reads` where `name` is not an imported module.
    fn off_a_name(
        &self,
        module: &ModuleNames,
        reads: &BTreeSet<(String, String)>,
        member: &str,
    ) -> bool {
        let is_object = |base: &str| {
            !module.imports.iter().any(|import| {
                base.strip_prefix(import.local.as_str())
                    .filter(|rest| rest.is_empty() || rest.starts_with('.'))
                    .is_some_and(|rest| self.is_module(import, rest))
            })
        };
        reads
            .iter()
            .any(|(base, attribute)| attribute == member && is_object(base))
    }

    /// [`Self::reads_member`] for a call on something other than `self` or
    /// `cls`, whose own methods the walk follows by class. An attribute that
    /// is only read is not a call.
    fn calls_on_some_object(&self, module: &ModuleNames, uses: &Uses, member: &str) -> bool {
        uses.others.contains(member) || self.off_a_name(module, &uses.called, member)
    }

    /// Whether `rest` of what `import` binds is a module, or comes from outside
    /// the project: `.path` of `import os`.
    fn is_module(&self, import: &Imported, rest: &str) -> bool {
        let whole = match &import.name {
            None => import.module.clone(),
            Some(name) => format!("{}.{name}", import.module),
        };
        self.modules.contains_key(&format!("{whole}{rest}"))
            || !(self.modules.contains_key(&whole) || self.modules.contains_key(&import.module))
    }

    /// Of the definitions that use `local`, those that `reads` accepts.
    /// `named` is what a test file uses where that is not the place itself. A
    /// helper there that no test calls does not make it a use, nor does a test
    /// that never runs; a helper is followed to the test that calls it.
    fn each_using(
        &self,
        (module, local): (&ModuleNames, &str),
        file: &Path,
        reads: &dyn Fn(&Uses) -> bool,
        skipped: &dyn Fn(&Defined) -> bool,
        named: Option<&str>,
        users: &mut Vec<User>,
    ) {
        let mut used = reads(&module.loose);
        for defined in module.touching(local).filter(|it| !skipped(it)) {
            if reads(&defined.uses) {
                used |= !self.is_idle(file, defined)
                    && (!defined.plain || is_run_by_name(&defined.name));
                users.push(place_in(file, &defined.name, None, false));
            }
            for (key, uses) in &defined.members {
                if reads(uses) {
                    used |= !self.never_runs(file, defined, key);
                    users.push(place_in(file, &defined.name, Some(key), false));
                }
            }
        }
        if used && is_test_file(file) && self.asserting.contains_key(file) {
            users.push(User::Test(file.to_path_buf(), named.map(str::to_string)));
        }
    }

    /// Tests and fixtures that take the fixture `name` as a parameter.
    fn requesting(
        &self,
        (name, autouse): (&str, bool),
        defined_in: &Path,
        users: &mut Vec<User>,
    ) -> Option<()> {
        // The other definitions of the fixture, of which the nearest to a test
        // serves it.
        let mut others = Vec::new();
        for file in &self.fixture_files {
            if file.as_path() != defined_in
                && self
                    .module(file)?
                    .definitions
                    .iter()
                    .any(|defined| defined.fixture.as_deref() == Some(name))
            {
                others.push(file.as_path());
            }
        }
        let serves = |file: &Path| {
            let distance = |from: &Path| served_from(from, file);
            distance(defined_in).is_some_and(|here| {
                !others
                    .iter()
                    .any(|other| distance(other).is_some_and(|there| there > here))
            })
        };
        for (file, requests) in self.asserting.iter().filter(|(file, _)| serves(file)) {
            let module = self.module(file)?;
            let replaced = |class: &str| {
                module
                    .definitions
                    .iter()
                    .any(|defined| defined.name == class && defined.own_fixtures.contains(name))
            };
            let asked = requests
                .get(name)
                .is_some_and(|classes| classes.iter().any(|class| !replaced(class)));
            // `@pytest.mark.usefixtures("app")` and `pytestmark`.
            let marked = || {
                module.loose.fixtures.contains(name)
                    || module.definitions.iter().any(|defined| {
                        defined.fixture.is_none()
                            && !self.is_idle(file, defined)
                            && (defined.uses.fixtures.contains(name)
                                || defined.members.iter().any(|(key, uses)| {
                                    uses.fixtures.contains(name)
                                        && !self.never_runs(file, defined, key)
                                }))
                    })
            };
            // A plugin module may not be loaded, a `conftest.py` always is.
            let applied = autouse && served_from(defined_in, file) > Some(0);
            if asked || applied || marked() {
                users.push(User::Test(file.clone(), Some(name.to_string())));
            }
        }
        // `def app(app)` extends the fixture it replaces.
        let extends = |file: &Path, defined: &Defined| {
            defined.fixture.as_deref() == Some(name)
                && file != defined_in
                && served_from(defined_in, file).is_some()
        };
        for file in &self.fixture_files {
            for defined in &self.module(file)?.definitions {
                if defined.fixture.is_some()
                    && defined.uses.fixtures.contains(name)
                    && (serves(file) || extends(file, defined))
                {
                    users.push(place_in(file, &defined.name, None, false));
                }
            }
        }
        Some(())
    }
}

/// How near a fixture of `defined_in` is to the tests of `file`, or `None` when
/// they do not see it: their own file is nearest, then a `conftest.py` by the
/// depth of its directory, then a plugin module. Another test file's fixture
/// serves that file.
fn served_from(defined_in: &Path, file: &Path) -> Option<usize> {
    if defined_in == file {
        return Some(usize::MAX);
    }
    if defined_in.file_name().is_some_and(|it| it == "conftest.py") {
        let directory = defined_in.parent()?;
        return file
            .starts_with(directory)
            .then(|| directory.components().count() + 1);
    }
    let test_module = defined_in
        .file_stem()
        .and_then(|stem| stem.to_str())
        .is_some_and(|stem| stem.starts_with("test_") || stem.ends_with("_test"));
    (!test_module).then_some(0)
}

/// What a runner calls by its name, in a module or a class.
fn is_run_by_name(name: &str) -> bool {
    matches!(
        name,
        "setup_module"
            | "setup_function"
            | "teardown_module"
            | "teardown_function"
            | "setUpModule"
            | "tearDownModule"
            | "load_tests"
            | "setup_class"
            | "setup_method"
            | "setUpClass"
            | "setUpTestData"
            | "setUp"
            | "asyncSetUp"
            | "tearDown"
    ) || name.starts_with("test")
        || name.starts_with("pytest_")
}

/// The spelling of a name that an import inside a function binds.
fn bound_inside(local: &str, module: &str, name: Option<&str>) -> String {
    format!("{local} {module} {}", name.unwrap_or_default())
}

/// A name as the file writes it.
fn written(name: &str) -> &str {
    name.split(' ').next().unwrap_or(name)
}

struct Name<'n> {
    /// The module object it is read off.
    module: Option<&'n str>,
    local: &'n str,
    member: Option<&'n str>,
    /// `member` and the methods it was reached from.
    own: &'n BTreeSet<String>,
    /// A use that only says a type does not count.
    valued: bool,
}

impl Name<'_> {
    /// `super().run()` still runs the method that `run` replaces.
    fn replaced_by(&self, class: &Defined) -> bool {
        class.members.iter().any(|(key, uses)| {
            let calls_it = uses.names.contains("super") && uses.attributes.contains(key);
            self.own.contains(key) && !calls_it
        })
    }
}

enum User {
    /// A test file, and what it uses when that is not the place itself: a
    /// module it hands on, or a fixture under its `name=`.
    Test(PathBuf, Option<String>),
    /// The flag is set where one object runs both: the same class, or one that
    /// extends it.
    Place(Place, bool),
}

/// Whether `name` stands in `source` as a word of its own.
fn has_word(source: &str, name: &str) -> bool {
    let part = |character: char| character.is_alphanumeric() || character == '_';
    source.match_indices(name).any(|(at, _)| {
        !source[..at].chars().next_back().is_some_and(part)
            && !source[at + name.len()..].chars().next().is_some_and(part)
    })
}

/// Python runs a dunder method for whoever uses the class.
fn is_dunder(name: &str) -> bool {
    name.starts_with("__") && name.ends_with("__")
}

fn place_in(file: &Path, name: &str, member: Option<&str>, same: bool) -> User {
    let place = Place {
        file: file.to_path_buf(),
        name: name.to_string(),
        member: member.filter(|name| !is_dunder(name)).map(str::to_string),
        owner: false,
    };
    User::Place(place, same)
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
    /// The definitions that mention `name`: as their own, as a base, in their
    /// code or as an attribute of a name there.
    fn touching(&self, name: &str) -> impl Iterator<Item = &Defined> {
        self.touching
            .get(name)
            .into_iter()
            .flatten()
            .filter_map(|index| self.definitions.get(*index))
    }

    fn index(&mut self) {
        for (index, defined) in self.definitions.iter().enumerate() {
            let bases = defined.extends.iter();
            let mut names: BTreeSet<&str> = bases
                .map(|base| base.rsplit('.').next().unwrap_or(base))
                .collect();
            names.insert(&defined.name);
            for uses in [&defined.uses]
                .into_iter()
                .chain(defined.members.iter().map(|(_, uses)| uses))
            {
                names.extend(uses.names.iter().map(String::as_str));
                names.extend(uses.reads.iter().map(|(_, read)| read.as_str()));
            }
            for name in names {
                self.touching
                    .entry(name.to_string())
                    .or_default()
                    .push(index);
            }
        }
    }

    fn read(file: &Path, source: &str) -> Option<Self> {
        let parsed = parse_module_shared(file, source).ok()?;
        let Mod::Module(module) = parsed.as_ref() else {
            return None;
        };
        let mut names = Self::default();
        names.define(file, &module.body);
        names.import(file, &module.body);
        names.index();
        Some(names)
    }

    fn define(&mut self, file: &Path, statements: &[Stmt]) {
        for statement in statements {
            match statement {
                Stmt::FunctionDef(function) => self.definitions.push(defined_function(
                    file,
                    &function.name,
                    &function.decorator_list,
                    &function.args,
                    statement,
                )),
                Stmt::AsyncFunctionDef(function) => self.definitions.push(defined_function(
                    file,
                    &function.name,
                    &function.decorator_list,
                    &function.args,
                    statement,
                )),
                Stmt::ClassDef(class) => self.definitions.push(defined_class(file, class)),
                Stmt::Assign(assign) => {
                    let mut names = BTreeSet::new();
                    for target in &assign.targets {
                        stored_names(target, &mut names);
                    }
                    self.assign(file, names, statement);
                }
                Stmt::AnnAssign(assign) => {
                    let mut names = BTreeSet::new();
                    stored_names(&assign.target, &mut names);
                    self.assign(file, names, statement);
                }
                Stmt::If(branch) => {
                    self.define(file, &branch.body);
                    self.define(file, &branch.orelse);
                }
                Stmt::Try(block) => {
                    self.define(file, &block.body);
                    for ast::ExceptHandler::ExceptHandler(handler) in &block.handlers {
                        self.define(file, &handler.body);
                    }
                    self.define(file, &block.orelse);
                    self.define(file, &block.finalbody);
                }
                Stmt::With(block) => self.define(file, &block.body),
                // `REDUCERS["tuple"] = f`, `REDUCERS.update(..)` and
                // `app.add_command(f)` change what the name they start with
                // leads to.
                _ => {
                    let uses = Uses::of(file, std::slice::from_ref(statement));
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

    fn assign(&mut self, file: &Path, names: BTreeSet<String>, statement: &Stmt) {
        if names.is_empty() {
            self.loose
                .add(&Uses::of(file, std::slice::from_ref(statement)));
        }
        for name in names {
            self.definitions.push(Defined {
                name,
                uses: Uses::of(file, std::slice::from_ref(statement)),
                ..Defined::default()
            });
        }
    }

    fn import(&mut self, file: &Path, statements: &[Stmt]) {
        let imports = &mut self.imports;
        visit_statements_while(statements, &mut |statement| {
            let body = match statement {
                Stmt::FunctionDef(function) => &function.body,
                Stmt::AsyncFunctionDef(function) => &function.body,
                _ => {
                    imports.extend(imported(file, statement));
                    return true;
                }
            };
            let global = global_names(body);
            visit_statements(body, &mut |statement| {
                imports.extend(imported(file, statement).into_iter().map(|import| {
                    if global.contains(&import.local) {
                        return import;
                    }
                    Imported {
                        local: bound_inside(&import.local, &import.module, import.name.as_deref()),
                        ..import
                    }
                }));
            });
            false
        });
    }
}

fn imported(file: &Path, statement: &Stmt) -> Vec<Imported> {
    match statement {
        Stmt::Import(import) => import
            .names
            .iter()
            .map(|alias| {
                let module = alias.name.to_string();
                Imported {
                    local: alias
                        .asname
                        .as_ref()
                        .map_or_else(|| module.clone(), ToString::to_string),
                    module,
                    name: None,
                }
            })
            .collect(),
        Stmt::ImportFrom(import) => {
            let module = import_source_module(file, import);
            import
                .names
                .iter()
                .map(|alias| Imported {
                    local: alias.asname.as_ref().unwrap_or(&alias.name).to_string(),
                    module: module.clone(),
                    name: Some(alias.name.to_string()),
                })
                .collect()
        }
        _ => Vec::new(),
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
fn stored_names(target: &Expr, names: &mut impl Extend<String>) {
    match target {
        Expr::Name(name) => {
            names.extend([name.id.to_string()]);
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
    file: &Path,
    name: &str,
    decorators: &[Expr],
    arguments: &ast::Arguments,
    statement: &Stmt,
) -> Defined {
    let mut uses = Uses::of(file, std::slice::from_ref(statement));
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
        autouse: decorators.iter().any(is_autouse),
        plain: decorators.is_empty(),
        ..Defined::default()
    }
}

fn is_autouse(decorator: &Expr) -> bool {
    matches!(decorator, Expr::Call(call) if call.keywords.iter().any(|keyword| {
        keyword.arg.as_ref().is_some_and(|name| name.as_str() == "autouse")
            && matches!(&keyword.value, Expr::Constant(constant)
                if matches!(constant.value, ast::Constant::Bool(true)))
    }))
}

fn string_literal(expression: &Expr) -> Option<String> {
    match expression {
        Expr::Constant(constant) => match &constant.value {
            ast::Constant::Str(text) => Some(text.clone()),
            _ => None,
        },
        _ => None,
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
            (Some("name"), value) => string_literal(value),
            _ => None,
        }
    }))
}

/// A method is a member; the class body, its decorators and its bases run for
/// everyone who uses the class.
fn defined_class(file: &Path, class: &ast::StmtClassDef) -> Defined {
    let mut own_fixtures = BTreeSet::new();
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
        let read = Uses::of(file, std::slice::from_ref(statement));
        let (name, decorators, arguments) = match statement {
            Stmt::FunctionDef(method) => (&method.name, &method.decorator_list, &method.args),
            Stmt::AsyncFunctionDef(method) => (&method.name, &method.decorator_list, &method.args),
            _ => {
                uses.add(&read);
                continue;
            }
        };
        own_fixtures.extend(
            decorators
                .iter()
                .find_map(fixture_name)
                .map(|named| named.unwrap_or_else(|| name.to_string()))
                // One that takes the fixture it replaces extends it.
                .filter(|fixture| parameter_names(arguments).all(|taken| taken != *fixture)),
        );
        members.push((name.to_string(), read));
    }
    Defined {
        name: class.name.to_string(),
        uses,
        members,
        extends: class
            .bases
            .iter()
            .filter_map(|base| match base {
                Expr::Subscript(generic) => dotted_path(&generic.value),
                base => dotted_path(base),
            })
            .collect(),
        own_fixtures,
        ..Defined::default()
    }
}

/// `a.b.c` as it is written, when it is only names, and where it starts.
fn dotted_path_at(expression: &Expr) -> Option<(String, TextSize)> {
    let mut first = expression;
    while let Expr::Attribute(attribute) = first {
        first = &attribute.value;
    }
    Some((dotted_path(expression)?, first.range().start()))
}

fn dotted_path(expression: &Expr) -> Option<String> {
    match expression {
        Expr::Name(name) => Some(name.id.to_string()),
        Expr::Attribute(attribute) => Some(format!(
            "{}.{}",
            dotted_path(&attribute.value)?,
            attribute.attr
        )),
        _ => None,
    }
}

fn global_names(statements: &[Stmt]) -> HashSet<String> {
    let mut names = HashSet::new();
    visit_statements(statements, &mut |statement| {
        if let Stmt::Global(global) = statement {
            names.extend(global.names.iter().map(ToString::to_string));
        }
    });
    names
}

/// The names one function, lambda or comprehension binds.
#[derive(Debug, Default)]
struct Scope {
    names: HashSet<String>,
    /// Names it imports, with the spelling [`ModuleNames::import`] gives them.
    imports: Vec<(String, String)>,
}

impl Scope {
    fn function(
        file: &Path,
        arguments: &ast::Arguments,
        body: &[Stmt],
        inner_targets: &HashSet<TextSize>,
    ) -> Self {
        let mut scope = Self {
            names: all_parameter_names(arguments).collect(),
            ..Self::default()
        };
        visit_statements_while(body, &mut |statement| {
            visit_statement_exprs(statement, &mut |expression| {
                if let Expr::Name(name) = expression
                    && matches!(name.ctx, ast::ExprContext::Store)
                    && !inner_targets.contains(&name.range().start())
                {
                    scope.names.insert(name.id.to_string());
                }
            });
            let nested = match statement {
                Stmt::FunctionDef(nested) => &nested.name,
                Stmt::AsyncFunctionDef(nested) => &nested.name,
                Stmt::ClassDef(nested) => &nested.name,
                Stmt::Try(block) => {
                    scope.names.extend(caught_names(&block.handlers));
                    return true;
                }
                Stmt::TryStar(block) => {
                    scope.names.extend(caught_names(&block.handlers));
                    return true;
                }
                _ => {
                    scope
                        .imports
                        .extend(imported(file, statement).into_iter().map(|import| {
                            let name = import.name.as_deref();
                            let spelled = bound_inside(&import.local, &import.module, name);
                            (import.local, spelled)
                        }));
                    return true;
                }
            };
            scope.names.insert(nested.to_string());
            false
        });
        let global = global_names(body);
        scope.names.retain(|name| !global.contains(name));
        scope.imports.retain(|(local, _)| !global.contains(local));
        scope
    }

    fn binds(&self, name: &str) -> bool {
        self.names.contains(name)
            || self
                .imports
                .iter()
                .any(|(local, _)| first_name(local) == name)
    }

    /// How a path that starts with a name bound here is spelled outside: not
    /// at all, unless an import binds it.
    fn spellings(&self, path: &str) -> Vec<String> {
        self.imports
            .iter()
            .filter(|(local, _)| local == path)
            .map(|(_, spelled)| spelled.clone())
            .collect()
    }
}

fn first_name(path: &str) -> &str {
    path.split('.').next().unwrap_or(path)
}

/// The scope that binds the name at a place in the source, for the names that
/// a scope inside the statements binds.
#[derive(Default)]
struct Bound {
    at: HashMap<TextSize, Rc<Scope>>,
}

impl Bound {
    fn of(file: &Path, statements: &[Stmt]) -> Self {
        let mut bound = Self::default();
        let mut inner_targets = HashSet::new();
        visit_exprs_in_statements(statements, &mut |expression| {
            for generator in generators(expression) {
                walk_expr(&generator.target, &mut |target| {
                    if let Expr::Name(name) = target {
                        inner_targets.insert(name.range().start());
                    }
                });
            }
        });
        // An outer scope comes first, and an inner one that binds the name too
        // takes its place.
        visit_statements(statements, &mut |statement| {
            let (arguments, body) = match statement {
                Stmt::FunctionDef(function) => (&function.args, &function.body),
                Stmt::AsyncFunctionDef(function) => (&function.args, &function.body),
                _ => return,
            };
            let scope = Rc::new(Scope::function(file, arguments, body, &inner_targets));
            visit_exprs_in_statements(body, &mut |expression| bound.mark(&scope, expression));
        });
        visit_exprs_in_statements(statements, &mut |expression| {
            let mut names: HashSet<String> = HashSet::new();
            let within = match expression {
                Expr::Lambda(lambda) => {
                    names.extend(all_parameter_names(&lambda.args));
                    lambda.body.as_ref()
                }
                _ => {
                    for generator in generators(expression) {
                        stored_names(&generator.target, &mut names);
                    }
                    expression
                }
            };
            if !names.is_empty() {
                let scope = Rc::new(Scope {
                    names,
                    ..Scope::default()
                });
                walk_expr(within, &mut |expression| bound.mark(&scope, expression));
            }
        });
        bound
    }

    fn mark(&mut self, scope: &Rc<Scope>, expression: &Expr) {
        if let Expr::Name(name) = expression
            && scope.binds(&name.id)
        {
            self.at.insert(name.range().start(), Rc::clone(scope));
        }
    }

    fn spellings(&self, path: &str, at: TextSize) -> Vec<String> {
        self.at
            .get(&at)
            .map_or_else(|| vec![path.to_string()], |scope| scope.spellings(path))
    }
}

fn generators(expression: &Expr) -> &[ast::Comprehension] {
    match expression {
        Expr::ListComp(comp) => &comp.generators,
        Expr::SetComp(comp) => &comp.generators,
        Expr::DictComp(comp) => &comp.generators,
        Expr::GeneratorExp(comp) => &comp.generators,
        _ => &[],
    }
}

fn caught_names(handlers: &[ast::ExceptHandler]) -> impl Iterator<Item = String> + '_ {
    handlers
        .iter()
        .filter_map(|ast::ExceptHandler::ExceptHandler(handler)| handler.name.as_ref())
        .map(ToString::to_string)
}

fn all_parameter_names(arguments: &ast::Arguments) -> impl Iterator<Item = String> + '_ {
    parameter_names(arguments).chain(
        [&arguments.vararg, &arguments.kwarg]
            .into_iter()
            .flatten()
            .map(|argument| argument.arg.to_string()),
    )
}

/// The names some code loads and the attributes it reads, before the names it
/// binds for itself are taken out.
#[derive(Default)]
struct Loads {
    names: Vec<(String, TextSize)>,
    /// Where a name is only the start of `name.attribute`.
    based: HashSet<TextSize>,
    /// The flag is set where the attribute is called.
    reads: Vec<(String, TextSize, String, bool)>,
    /// Where an attribute that is called ends.
    called: HashSet<TextSize>,
    /// Where a name only says a type.
    typed: HashSet<TextSize>,
    /// The bare names that are called.
    called_names: HashSet<String>,
}

/// The expressions of a statement that only say a type.
fn type_hints(statement: &Stmt) -> Vec<&Expr> {
    match statement {
        Stmt::FunctionDef(function) => {
            let mut found = argument_hints(&function.args);
            found.extend(function.returns.as_deref());
            found
        }
        Stmt::AsyncFunctionDef(function) => {
            let mut found = argument_hints(&function.args);
            found.extend(function.returns.as_deref());
            found
        }
        Stmt::AnnAssign(assign) => vec![assign.annotation.as_ref()],
        _ => Vec::new(),
    }
}

fn argument_hints(arguments: &ast::Arguments) -> Vec<&Expr> {
    [&arguments.vararg, &arguments.kwarg]
        .into_iter()
        .flatten()
        .filter_map(|argument| argument.annotation.as_deref())
        .collect()
}

fn note_names(expression: &Expr, at: &mut HashSet<TextSize>) {
    walk_expr(expression, &mut |expression| {
        if let Expr::Name(name) = expression {
            at.insert(name.range().start());
        }
    });
}

impl Uses {
    /// What the statements use, without the names the functions among them
    /// bind for themselves.
    fn of(file: &Path, statements: &[Stmt]) -> Self {
        let (mut uses, mut loads) = (Self::default(), Loads::default());
        let mut looked_up: Vec<(String, (String, String))> = Vec::new();
        visit_statements(statements, &mut |statement| {
            for hint in type_hints(statement) {
                note_names(hint, &mut loads.typed);
            }
            if let Stmt::Assign(assign) = statement
                && let [Expr::Name(target)] = assign.targets.as_slice()
                && let Expr::Call(lookup) = assign.value.as_ref()
                && let Some(lookup) = by_text_lookup(lookup)
            {
                looked_up.push((target.id.to_string(), lookup));
            }
            // `run: Callable = getattr(self, name)`.
            if let Stmt::AnnAssign(assign) = statement
                && let Expr::Name(target) = assign.target.as_ref()
                && let Some(Expr::Call(lookup)) = assign.value.as_deref()
                && let Some(lookup) = by_text_lookup(lookup)
            {
                looked_up.push((target.id.to_string(), lookup));
            }
        });
        visit_exprs_in_statements(statements, &mut |expression| {
            uses.note(expression, &mut loads);
        });
        uses.own_by_text.extend(
            looked_up
                .into_iter()
                .filter(|(name, _)| loads.called_names.contains(name))
                .map(|(_, lookup)| lookup),
        );
        uses.settle(loads, &Bound::of(file, statements));
        uses
    }

    fn expression(&mut self, expression: &Expr) {
        let mut loads = Loads::default();
        walk_expr(expression, &mut |expression| {
            self.note(expression, &mut loads);
        });
        self.settle(loads, &Bound::default());
    }

    fn note(&mut self, expression: &Expr, loads: &mut Loads) {
        if let Expr::Call(call) = expression {
            match call.func.as_ref() {
                Expr::Attribute(called) => {
                    loads.called.insert(called.range().end());
                }
                // `getattr(self, name)(..)`: what the lookup gives is called.
                Expr::Call(lookup) => {
                    self.own_by_text.extend(by_text_lookup(lookup));
                }
                Expr::Name(check) if matches!(check.id.as_str(), "isinstance" | "issubclass") => {
                    if let Some(types) = call.args.get(1) {
                        note_names(types, &mut loads.typed);
                    }
                }
                // `run = getattr(self, name)` ... `run(..)`.
                Expr::Name(called) => {
                    loads.called_names.insert(called.id.to_string());
                }
                _ => {}
            }
        }
        match expression {
            Expr::Name(name) if matches!(name.ctx, ast::ExprContext::Load) => {
                loads
                    .names
                    .push((name.id.to_string(), name.range().start()));
            }
            Expr::Attribute(attribute) => {
                let read = attribute.attr.to_string();
                if let Expr::Name(base) = attribute.value.as_ref() {
                    loads.based.insert(base.range().start());
                    if matches!(base.id.as_str(), "self" | "cls") {
                        self.own.insert(read.clone());
                    }
                }
                if !matches!(attribute.ctx, ast::ExprContext::Load) {
                    return;
                }
                let called = loads.called.contains(&attribute.range().end());
                match dotted_path_at(&attribute.value) {
                    Some((base, at)) => loads.reads.push((base, at, read, called)),
                    None => {
                        if called {
                            self.others.insert(read.clone());
                        }
                        self.attributes.insert(read);
                    }
                }
            }
            Expr::Call(call)
                if matches!(call.func.as_ref(), Expr::Attribute(mark)
                    if mark.attr.as_str() == "usefixtures") =>
            {
                self.fixtures
                    .extend(call.args.iter().filter_map(string_literal));
            }
            _ => {}
        }
    }

    fn settle(&mut self, loads: Loads, bound: &Bound) {
        for (name, at) in loads.names {
            let spelled = bound.spellings(&name, at);
            if !loads.based.contains(&at) {
                self.bare.extend(spelled.iter().cloned());
            }
            if !loads.typed.contains(&at) {
                self.valued.extend(spelled.iter().cloned());
            }
            self.names.extend(spelled);
        }
        for (base, at, attribute, called) in loads.reads {
            let spelled = bound.spellings(&base, at);
            if spelled.is_empty() {
                if called && !matches!(base.as_str(), "self" | "cls") {
                    self.others.insert(attribute.clone());
                }
                self.attributes.insert(attribute);
                continue;
            }
            for base in spelled {
                let read = (base, attribute.clone());
                if called {
                    self.called.insert(read.clone());
                }
                if !loads.typed.contains(&at) {
                    self.valued_reads.insert(read.clone());
                }
                self.reads.insert(read);
            }
        }
    }

    fn add(&mut self, other: &Self) {
        self.names.extend(other.names.iter().cloned());
        self.bare.extend(other.bare.iter().cloned());
        self.attributes.extend(other.attributes.iter().cloned());
        self.reads.extend(other.reads.iter().cloned());
        self.own.extend(other.own.iter().cloned());
        self.own_by_text.extend(other.own_by_text.iter().cloned());
        self.others.extend(other.others.iter().cloned());
        self.called.extend(other.called.iter().cloned());
        self.valued.extend(other.valued.iter().cloned());
        self.valued_reads.extend(other.valued_reads.iter().cloned());
        self.fixtures.extend(other.fixtures.iter().cloned());
    }
}

#[cfg(test)]
#[path = "caller_reach_tests.rs"]
mod tests;

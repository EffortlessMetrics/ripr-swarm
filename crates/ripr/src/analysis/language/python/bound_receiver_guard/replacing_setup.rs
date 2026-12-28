//! What the code of a test file outside its tests may replace (#22176).
//!
//! `Stats.record = fake` at module scope, or in a `setUpClass`, replaces the
//! method for every later `Stats(1).record(3)`, and the test body shows no
//! sign of it. Which hooks, fixtures, helpers and context managers run before
//! a test is not traced: following them left a hole for every way one can
//! reach another. A write anywhere outside the tests counts for each test of
//! the file, except in a fixture or a helper that nothing in the file names, or
//! only other tests do.
//!
//! Writes are read by the rules the test body is read by. A function of
//! another test file is not read, but it may replace the class it is handed,
//! so a class handed to one counts as replaced.
//!
//! A module function is replaced on its module, so a write counts for it only
//! when it is made on the owner's module, under any name: `price` is an
//! attribute of many objects (`order.price = 3`), and most are not that module
//! (#22236). A write on the imported name itself (`prices.price = fake`) at
//! module level, in a hook or in a fixture is read by
//! `fixture_substitution.rs`, which knows the tests it runs for.
//!
//! Not read: a function of another file that is not handed the class or the
//! module, and what other tests of the file leave behind.

mod code_facts;

use self::code_facts::{Call, CodeFacts, Modules, ParameterWrite, is_false, names_in};
use super::super::fixture_substitution::{
    ANY_FIXTURE, fixture_aliases, fixture_decorator, renamed_to,
};
use super::super::source_utils::text_for_range;
use super::super::{PythonImport, PythonOwner, PythonTest};
use super::{Replaced, callee_text, is_python_identifier_char};
use rustpython_parser::ast::{self, Expr, Ranged, Stmt};
use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;

/// The names the code around a test may replace.
#[derive(Clone, Debug, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub(in super::super) struct SetupReplacements {
    /// By code that counts for every test of the module.
    shared: Arc<Part>,
    /// By the test's own decorators, and the fixtures and helpers that only
    /// tests name.
    own: Part,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
struct Part {
    /// Attribute names it writes or may write.
    replaced: Replaced,
    /// Names, as imported, it hands to a function that may write them.
    handed: BTreeSet<String>,
    /// What it writes, or may write, on an imported object.
    on_imports: BTreeSet<ImportWrite>,
    /// Whether it writes a name ripr cannot read on an object it cannot name.
    on_unknown: bool,
}

#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, serde::Serialize, serde::Deserialize)]
struct ImportWrite {
    /// The dotted import path of the object.
    path: String,
    /// The attribute, or none when it can be any.
    name: Option<String>,
    /// As [`super::Write::in_fixture_rules`].
    in_fixture_rules: bool,
    /// As [`super::Write::second_name`].
    second_name: Option<String>,
}

impl SetupReplacements {
    /// Whether the setup may replace `owner`: a method on its class, and a
    /// function, or a whole class, on its module. For a function nested in
    /// another, replacing the outer one counts too.
    ///
    /// With `stores`, the test reads a field the owner stores. Factories fill
    /// fields under computed names (`for key in data: setattr(user, key, ..)`)
    /// next to such tests, so a write of a name ripr cannot read counts then
    /// only when it may be made on the class (#22236).
    fn may_replace(&self, test: &PythonTest, owner: &PythonOwner, stores: bool) -> bool {
        let names: Vec<&str> = owner.qualified_name.split('.').collect();
        let written = names.iter().skip(1);
        let holders = names.iter().rev().skip(1);
        [self.shared.as_ref(), &self.own].into_iter().any(|part| {
            written.clone().any(|name| {
                if stores {
                    part.replaced.names_method(name)
                } else {
                    part.replaced.may_name(name)
                }
            }) || (stores
                && names.len() > 1
                && (part.on_unknown
                    || part.on_imports.iter().any(|write| {
                        let class = write.path.rsplit('.').next().unwrap_or(&write.path);
                        write.name.is_none() && holders.clone().any(|name| *name == class)
                    })))
                || holders.clone().any(|name| part.handed.contains(*name))
                || part.on_imports.iter().any(|write| {
                    (!write.in_fixture_rules
                        || write
                            .second_name
                            .as_deref()
                            .is_some_and(|root| !spells_on(&test.body_text, root)))
                        && write
                            .name
                            .as_deref()
                            .is_none_or(|name| names.first() == Some(&name))
                        && holds_the_owner(&write.path, owner)
                })
        })
    }
}

/// Whether `object`, a dotted import path, is the module of `owner` or one
/// that exports it again.
fn holds_the_owner(object: &str, owner: &PythonOwner) -> bool {
    let object = object.trim_start_matches('.');
    let file = super::super::source_utils::normalized_path(&owner.file);
    let module = file.strip_suffix(".py").unwrap_or(&file).replace('/', ".");
    let module = module.strip_suffix(".__init__").unwrap_or(&module);
    module == object
        || module
            .strip_suffix(object)
            .is_some_and(|package| package.ends_with('.') && !object.is_empty())
        || owner.reexport_modules.iter().any(|known| known == object)
}

/// Whether code outside the tests may replace `owner` for `test`.
pub(in super::super) fn setup_replaces_owner(test: &PythonTest, owner: &PythonOwner) -> bool {
    test.constant_rebinding
        .setup_replacements
        .may_replace(test, owner, false)
}

/// The same for a test that reads a field `owner` stores.
pub(in super::super) fn setup_replaces_storing_owner(
    test: &PythonTest,
    owner: &PythonOwner,
) -> bool {
    test.constant_rebinding
        .setup_replacements
        .may_replace(test, owner, true)
}

/// Record on each test what the code around it may replace.
pub(in super::super) fn attach_setup_replacements(
    source: &str,
    module: &[Stmt],
    imports: &[PythonImport],
    tests: &mut [PythonTest],
) {
    let test_names = tests
        .iter()
        .map(|test| test.qualified_name.clone())
        .collect();
    let package = tests.first().map(|test| {
        let file = super::super::source_utils::normalized_path(&test.file);
        let mut package: Vec<String> = file.split('/').map(str::to_string).collect();
        package.pop();
        package
    });
    let mut outside = Outside {
        source,
        package: package.unwrap_or_default(),
        fixture_aliases: fixture_aliases(imports),
        test_names,
        modules: BTreeMap::new(),
        defined: BTreeSet::new(),
        shared: CodeFacts::default(),
        on_request: Vec::new(),
        own: BTreeMap::new(),
        functions: BTreeMap::new(),
        bases: BTreeMap::new(),
        hand_on: Vec::new(),
        read_functions: 0,
    };
    super::super::module_constants::visit_statements(module, &mut |stmt| {
        outside.read_name(stmt);
    });
    outside.read_suite(module, "");
    outside.attach(tests);
}

/// A fixture or a module-level helper, which runs only where it is named.
struct OnRequest {
    /// The names it answers to.
    names: Vec<String>,
    facts: CodeFacts,
}

/// What a call may run.
#[derive(PartialEq, Eq, PartialOrd, Ord)]
enum Runs<'a> {
    /// A function that may write any name.
    OutOfSight,
    /// A function of the file ripr cannot follow it to.
    AnyFunction,
    /// These functions of the file.
    Functions(BTreeSet<&'a str>),
}

struct Outside<'a> {
    source: &'a str,
    /// The directories that hold the file.
    package: Vec<String>,
    fixture_aliases: Vec<String>,
    test_names: BTreeSet<String>,
    /// The modules the imports of the file, at any depth, bind a name from.
    modules: Modules,
    /// The functions, classes and assigned attributes of the file, at any
    /// depth: what `object.name(...)` may run.
    defined: BTreeSet<String>,
    shared: CodeFacts,
    /// Fixtures and helpers that run only where they are named.
    on_request: Vec<OnRequest>,
    /// The decorators of each test, with their text.
    own: BTreeMap<String, (CodeFacts, String)>,
    /// What each function and method of the file writes on the objects it
    /// receives, with the names and attributes it spells: one may hand its
    /// object on. A class stands for the methods that run when it is called or
    /// entered.
    functions: BTreeMap<String, (BTreeSet<ParameterWrite>, BTreeSet<String>)>,
    /// The bases of each class of the file, with its metaclass.
    bases: BTreeMap<String, BTreeSet<String>>,
    /// The names each function goes by in `functions`, with the calls that may
    /// hand its parameters on.
    hand_on: Vec<(Vec<String>, CodeFacts)>,
    /// How many functions were read.
    read_functions: usize,
}

impl ParameterWrite {
    /// Of any name, on the object itself.
    fn anything() -> Self {
        Self {
            below: String::new(),
            name: None,
        }
    }
}

/// The functions the runner calls around tests. `setup_prices` is a helper.
const SETUP_HOOKS: [&str; 9] = [
    "asyncSetUp",
    "setUp",
    "setUpClass",
    "setUpModule",
    "setup",
    "setup_class",
    "setup_function",
    "setup_method",
    "setup_module",
];
const TEARDOWN_HOOKS: [&str; 9] = [
    "asyncTearDown",
    "tearDown",
    "tearDownClass",
    "tearDownModule",
    "teardown",
    "teardown_class",
    "teardown_function",
    "teardown_method",
    "teardown_module",
];

impl Outside<'_> {
    fn read_name(&mut self, stmt: &Stmt) {
        match stmt {
            Stmt::FunctionDef(function) => {
                self.defined.insert(function.name.to_string());
            }
            Stmt::AsyncFunctionDef(function) => {
                self.defined.insert(function.name.to_string());
            }
            Stmt::ClassDef(class) => {
                self.defined.insert(class.name.to_string());
                self.read_class_attributes(&class.body);
                let bases = class.bases.iter();
                let named = class.keywords.iter().map(|keyword| &keyword.value);
                self.bases
                    .entry(class.name.to_string())
                    .or_default()
                    .extend(bases.chain(named).flat_map(names_in));
            }
            // `self.prepare = helper`.
            Stmt::Assign(assign) => {
                for target in &assign.targets {
                    if let Expr::Attribute(attribute) = target {
                        self.defined.insert(attribute.attr.to_string());
                    }
                }
            }
            Stmt::Import(import) => {
                for name in &import.names {
                    let module = name.name.to_string();
                    let bound = name.asname.as_ref().map_or_else(
                        || module.split('.').next().unwrap_or_default().to_string(),
                        ToString::to_string,
                    );
                    self.modules.entry(bound).or_default().insert(module);
                }
            }
            Stmt::ImportFrom(import) => {
                // A path that starts with a dot is relative to the root.
                let level = import.level.map_or(0, |level| level.to_usize());
                let kept = (self.package.len() + 1).saturating_sub(level);
                let mut module = String::new();
                if level > 0 {
                    for directory in self.package.iter().take(kept) {
                        module.push('.');
                        module.push_str(directory);
                    }
                    module.push('.');
                }
                module.push_str(import.module.as_deref().unwrap_or_default());
                let module = module.trim_end_matches('.');
                let module = if level > 0 && module.is_empty() {
                    "."
                } else {
                    module
                };
                for name in &import.names {
                    let bound = name.asname.as_ref().unwrap_or(&name.name).to_string();
                    if bound != name.name.as_str() {
                        self.shared.bind_name(&bound, name.name.to_string());
                    }
                    // `from tests import helpers` binds a module.
                    self.modules
                        .entry(bound)
                        .or_default()
                        .insert(format!("{module}.{}", name.name));
                }
            }
            _ => {}
        }
    }

    /// `prepare = staticmethod(helper)` in a class body, under an `if` too.
    fn read_class_attributes(&mut self, body: &[Stmt]) {
        for stmt in body {
            if let Stmt::Assign(assign) = stmt {
                for target in &assign.targets {
                    if let Expr::Name(name) = target {
                        self.defined.insert(name.id.to_string());
                    }
                }
            }
            for suite in super::compound_suites(stmt).into_iter().flatten() {
                self.read_class_attributes(suite);
            }
        }
    }

    fn read_suite(&mut self, suite: &[Stmt], class: &str) {
        let qualified = |name: &str| {
            if class.is_empty() {
                name.to_string()
            } else {
                format!("{class}.{name}")
            }
        };
        for stmt in suite {
            match stmt {
                Stmt::FunctionDef(function) => self.read_function(
                    stmt,
                    &function.name,
                    &qualified(&function.name),
                    &function.decorator_list,
                    &function.args,
                    !class.is_empty(),
                ),
                Stmt::AsyncFunctionDef(function) => self.read_function(
                    stmt,
                    &function.name,
                    &qualified(&function.name),
                    &function.decorator_list,
                    &function.args,
                    !class.is_empty(),
                ),
                Stmt::ClassDef(inner) => {
                    // A `patch` decorator works for the tests of the class
                    // alone, and the fixture rules read it.
                    let mut header = CodeFacts::default();
                    header.read_header(stmt);
                    header.leave_to_fixture_rules(&self.modules);
                    self.shared.merge(header);
                    self.read_suite(&inner.body, &qualified(&inner.name));
                }
                Stmt::Import(_) | Stmt::ImportFrom(_) => {}
                // A compound statement can hold tests and fixtures.
                _ => match super::compound_suites(stmt) {
                    Some(suites) => {
                        self.read_shared(class, |facts| facts.read_header(stmt));
                        for suite in suites {
                            self.read_suite(suite, class);
                        }
                    }
                    None => self.read_shared(class, |facts| facts.read(stmt, None)),
                },
            }
        }
    }

    /// Read code of the module, or of the body of `class`.
    fn read_shared(&mut self, class: &str, read: impl FnOnce(&mut CodeFacts)) {
        let mut facts = CodeFacts::default();
        read(&mut facts);
        if class.is_empty() {
            facts.leave_to_fixture_rules(&self.modules);
        }
        self.shared.merge(facts);
    }

    fn read_function(
        &mut self,
        stmt: &Stmt,
        name: &str,
        qualified: &str,
        decorators: &[Expr],
        args: &ast::Arguments,
        is_member: bool,
    ) {
        let fixture = fixture_decorator(decorators, &self.fixture_aliases);
        // A fixture can be named like a test (`test_client`), and a test under
        // an `if` is not on the list.
        if fixture.is_none() && (self.test_names.contains(qualified) || name.starts_with("test")) {
            let (facts, text) = self.own.entry(qualified.to_string()).or_default();
            for decorator in decorators {
                facts.read_decorator(decorator);
                text.push_str(&text_for_range(self.source, decorator.range()));
                text.push(' ');
            }
            return;
        }
        let is_static = decorators
            .iter()
            .any(|decorator| callee_text(decorator).as_deref() == Some("staticmethod"));
        let receiver = args
            .posonlyargs
            .iter()
            .chain(&args.args)
            .next()
            .filter(|_| is_member && !is_static)
            .map(|arg| arg.def.arg.as_str());
        let mut facts = CodeFacts::default();
        facts.read_parameters(args);
        facts.read(stmt, receiver);
        let written = facts.written_on_parameters();
        let class = qualified.rsplit('.').nth(1).filter(|_| {
            is_member
                && matches!(
                    name,
                    "__init__" | "__post_init__" | "__enter__" | "__call__"
                )
        });
        let names: Vec<String> = std::iter::once(name)
            .chain(class)
            .map(str::to_string)
            .collect();
        for name in &names {
            let (writes, words) = self.functions.entry(name.clone()).or_default();
            writes.extend(written.iter().cloned());
            words.extend(facts.words.union(&facts.attributes).cloned());
        }
        if TEARDOWN_HOOKS.contains(&name) {
            facts.runs_after_the_test();
        } else if fixture.is_some() || SETUP_HOOKS.contains(&name) {
            facts.leave_to_fixture_rules(&self.modules);
        }
        self.hand_on.push((names, facts.what_it_hands_on()));
        self.read_functions += 1;
        facts.keep_names_apart(stmt, self.read_functions, &self.modules);
        // The runner calls a hook, and a decorator may call what it wraps. A
        // `teardown_module` runs after the tests.
        let is_helper = !is_member
            && decorators.is_empty()
            && !name.starts_with("pytest_")
            && !name.to_ascii_lowercase().starts_with("setup");
        let names = match fixture {
            Some(decorator) => requested_names(name, decorator),
            None => is_helper.then(|| vec![name.to_string()]),
        };
        match names {
            Some(names) => self.on_request.push(OnRequest { names, facts }),
            None => self.shared.merge(facts),
        }
    }

    fn attach(mut self, tests: &mut [PythonTest]) {
        // One that code outside the tests names (another fixture's parameter,
        // a call, a `usefixtures` mark of a class) may run for any test.
        let mut waiting: Vec<Option<OnRequest>> = self.on_request.drain(..).map(Some).collect();
        let mut by_name: BTreeMap<String, Vec<usize>> = BTreeMap::new();
        for (at, code) in waiting.iter().enumerate() {
            for name in code.iter().flat_map(|code| &code.names) {
                by_name.entry(name.clone()).or_default().push(at);
            }
        }
        let mut words: Vec<String> = self.shared.words.iter().cloned().collect();
        while let Some(word) = words.pop() {
            for at in by_name.remove(&word).into_iter().flatten() {
                if let Some(code) = waiting.get_mut(at).and_then(Option::take) {
                    words.extend(code.facts.words.iter().cloned());
                    self.shared.merge(code.facts);
                }
            }
        }
        self.on_request = waiting.into_iter().flatten().collect();
        let hands_on = std::iter::once(&self.shared)
            .chain(self.on_request.iter().map(|fixture| &fixture.facts))
            .any(|facts| facts.hands_parameters_on(&self.modules, &self.shared));
        for (names, facts) in std::mem::take(&mut self.hand_on) {
            if facts.hands_parameters_on(&self.modules, &self.shared) {
                for name in names {
                    let (writes, _) = self.functions.entry(name).or_default();
                    writes.insert(ParameterWrite::anything());
                }
            }
        }
        let shared = Arc::new(self.answer(&[&self.shared], hands_on));
        let every_request = {
            let facts: Vec<&CodeFacts> = self
                .on_request
                .iter()
                .map(|fixture| &fixture.facts)
                .collect();
            self.answer(&facts, hands_on)
        };
        let mut by_name: BTreeMap<&str, Vec<usize>> = BTreeMap::new();
        for (at, fixture) in self.on_request.iter().enumerate() {
            for name in &fixture.names {
                by_name.entry(name).or_default().push(at);
            }
        }
        for test in tests {
            let mut facts: Vec<&CodeFacts> = Vec::new();
            let mut names: Vec<&str> = test.fixtures.iter().map(String::as_str).collect();
            if let Some((own, text)) = self.own.get(&test.qualified_name) {
                facts.push(own);
                names.extend(identifiers(text));
            }
            names.extend(identifiers(&test.body_text));
            let mut taken: BTreeSet<usize> = BTreeSet::new();
            while let Some(name) = names.pop() {
                for at in by_name.get(name).into_iter().flatten() {
                    if let Some(fixture) = self.on_request.get(*at)
                        && taken.insert(*at)
                    {
                        names.extend(fixture.facts.words.iter().map(String::as_str));
                        facts.push(&fixture.facts);
                    }
                }
            }
            let mut own = self.answer(&facts, hands_on);
            if test.body_text.contains("getfixturevalue") {
                own.replaced.merge(&every_request.replaced);
                own.handed.extend(every_request.handed.iter().cloned());
                own.on_imports
                    .extend(every_request.on_imports.iter().cloned());
                own.on_unknown |= every_request.on_unknown;
            }
            test.constant_rebinding.setup_replacements = Arc::new(SetupReplacements {
                shared: shared.clone(),
                own,
            });
        }
    }

    /// What `call` runs, when it runs a function of the file.
    fn run_by(&self, call: &Call, facts: &CodeFacts) -> Runs<'_> {
        let named: BTreeSet<&str> = call
            .may_name(&[facts, &self.shared])
            .into_iter()
            .filter_map(|name| self.functions.get_key_value(name))
            .map(|(name, _)| name.as_str())
            .collect();
        if named.is_empty() {
            Runs::AnyFunction
        } else {
            Runs::Functions(named)
        }
    }

    /// What `functions`, and those they name, write on an object they receive.
    fn written_by<'b>(
        &'b self,
        functions: impl IntoIterator<Item = &'b str>,
    ) -> BTreeSet<ParameterWrite> {
        let mut pending: Vec<&str> = functions.into_iter().collect();
        let mut seen: BTreeSet<&str> = BTreeSet::new();
        let mut found = BTreeSet::new();
        while let Some(name) = pending.pop() {
            if !seen.insert(name) {
                continue;
            }
            // `Kit(module)` can run what a base of `Kit` defines.
            pending.extend(
                self.bases
                    .get(name)
                    .into_iter()
                    .flatten()
                    .map(String::as_str),
            );
            if let Some((writes, words)) = self.functions.get(name) {
                found.extend(writes.iter().cloned());
                pending.extend(words.iter().map(String::as_str));
            }
        }
        found
    }

    /// What `code` may replace. With `hands_on`, some helper of the file hands
    /// its own parameter to a function that may write it, so each call of a
    /// function of the file may.
    fn answer(&self, code: &[&CodeFacts], hands_on: bool) -> Part {
        let mut answer = Part::default();
        for facts in code {
            answer.replaced.merge(&facts.replaced);
            // What each callee is handed.
            let mut received: BTreeMap<Runs<'_>, BTreeSet<&str>> = BTreeMap::new();
            for call in &facts.calls {
                let runs_this_file = call.may_run_this_file(&self.modules, &self.defined);
                let out_of_sight = facts.may_write(call, &self.modules, &self.shared);
                if out_of_sight || (hands_on && runs_this_file) {
                    answer
                        .handed
                        .extend(call.handed.iter().chain(&call.spelled).cloned());
                }
                if !out_of_sight && !runs_this_file {
                    continue;
                }
                if !call.objects.is_empty() {
                    let runs = if out_of_sight {
                        Runs::OutOfSight
                    } else {
                        self.run_by(call, facts)
                    };
                    received
                        .entry(runs)
                        .or_default()
                        .extend(call.objects.iter().map(String::as_str));
                }
            }
            for (runs, objects) in received {
                let paths: BTreeSet<String> = objects
                    .into_iter()
                    .flat_map(|object| facts.imported_as(object, &self.modules, &self.shared))
                    .collect();
                if paths.is_empty() {
                    continue;
                }
                let writes = match runs {
                    Runs::OutOfSight => BTreeSet::from([ParameterWrite::anything()]),
                    Runs::AnyFunction => self.written_by(self.functions.keys().map(String::as_str)),
                    Runs::Functions(functions) => self.written_by(functions),
                };
                for path in &paths {
                    answer
                        .on_imports
                        .extend(writes.iter().map(|write| ImportWrite {
                            path: format!("{path}{}", write.below),
                            name: write.name.clone(),
                            in_fixture_rules: false,
                            second_name: None,
                        }));
                }
            }
        }
        // One piece of code can bind the attribute another writes on.
        let mut together = CodeFacts::default();
        for facts in code {
            together.bind_as(facts);
        }
        for write in std::mem::take(&mut answer.replaced.on) {
            let Some(object) = &write.object else {
                answer.on_unknown |= write.name.is_none();
                continue;
            };
            // `patch(TARGET)`, and `patch.object(TARGET, name)`.
            if !write.is_path {
                for path in together.spelled_as(object, &self.shared) {
                    let whole = (path.as_str(), write.name.as_deref());
                    let split = path.rsplit_once('.').filter(|_| write.name.is_none());
                    for (path, name) in std::iter::once(whole)
                        .chain(split.map(|(object, name)| (object, Some(name))))
                    {
                        answer.on_imports.insert(ImportWrite {
                            path: path.to_string(),
                            name: name.map(str::to_string),
                            in_fixture_rules: write.in_fixture_code,
                            second_name: None,
                        });
                    }
                }
            }
            let paths: BTreeSet<String> = if write.is_path {
                BTreeSet::from([object.clone()])
            } else {
                together.imported_as(object, &self.modules, &self.shared)
            };
            for path in paths {
                answer.on_imports.insert(ImportWrite {
                    path,
                    name: write.name.clone(),
                    in_fixture_rules: write.in_fixture_rules,
                    second_name: write.second_name.clone(),
                });
            }
        }
        // `target = Stats` before `install(target)`, and imports under
        // another name.
        let mut pending: Vec<String> = answer.handed.iter().cloned().collect();
        while let Some(name) = pending.pop() {
            for value in code
                .iter()
                .copied()
                .chain(std::iter::once(&self.shared))
                .filter_map(|facts| facts.aliases.get(&name))
                .flatten()
            {
                if answer.handed.insert(value.clone()) {
                    pending.push(value.clone());
                }
            }
        }
        answer
    }
}

/// The names a test asks for the fixture by, or `None` when it can run without
/// being asked for by a name ripr can read.
fn requested_names(name: &str, decorator: &Expr) -> Option<Vec<String>> {
    let mut names = vec![name.to_string()];
    if let Expr::Call(call) = decorator {
        for keyword in &call.keywords {
            match keyword.arg.as_deref()? {
                "name" => names.push(renamed_to(decorator).filter(|name| name != ANY_FIXTURE)?),
                "autouse" if !is_false(&keyword.value) => return None,
                _ => {}
            }
        }
    }
    Some(names)
}

/// Whether `text` reads something of `object`, a name: `object.price`.
fn spells_on(text: &str, object: &str) -> bool {
    text.match_indices(object).any(|(at, _)| {
        text[at + object.len()..].starts_with('.')
            && !text[..at]
                .chars()
                .next_back()
                .is_some_and(|before| before == '.' || is_python_identifier_char(before))
    })
}

fn identifiers(text: &str) -> impl Iterator<Item = &str> {
    text.split(|ch: char| !is_python_identifier_char(ch))
        .filter(|word| !word.is_empty())
}

#[cfg(test)]
mod tests;

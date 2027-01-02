//! Fixtures and setup code that replace the owner around a test.
//!
//! A test that asserts `calc.price(3) == 6` while an autouse (or requested)
//! fixture runs `monkeypatch.setattr(calc, "price", lambda x: x * 2)` never
//! executes the changed `price`: the assertion is satisfied by the stand-in.
//! An inline substitution in the test body already keeps the `mocked_module`
//! limit (`static_limits::test_has_mocked_module`); this module extends that
//! same owner to code the test does not spell but pytest or unittest runs
//! around it:
//!
//! - an autouse fixture in the test's module, its class or a `conftest.py` up
//!   the directory chain;
//! - a fixture the test names as a parameter, or a `usefixtures` mark names
//!   (test, class or `pytestmark`), and every fixture those request;
//! - a `setUp` / `setup_method` style hook or a class decorator of the test's
//!   class, a module setup hook, a `pytest_*` hook, or top-level code of the
//!   test's module or a chain conftest.
//!
//! The read is a closed allow-list: reachable code that uses any substitution
//! form (the test-body forms, plus builtin `setattr`, `patch.dict`,
//! `sys.modules`, `reload`, `__dict__` and assignment to an attribute of an
//! imported module) keeps the limit, because the read cannot prove the target
//! unrelated to the owner. Fixtures that only create data, change directory,
//! set environment variables or the like use none of these forms and keep
//! their credit. A helper of the same file that such code calls is followed
//! (`helpers`, #22845); one imported from another file is not (a limit of this
//! read, not a claim of absence).
//!
//! The same reach answers a second question (#17964): a fixture, a class or
//! module setup hook that pytest or unittest calls for the test, or
//! `pytest_runtest_setup`, whose body skips
//! unconditionally before it yields or returns keeps the test body from
//! running, so the test carries an activation control like a skip mark. Only
//! a skip that is a direct statement of the hook's body, or of a helper such a
//! statement calls, counts; a skip under an `if`, or in a helper or base class
//! of another file, is not read. For this question a fixture name means the
//! definition pytest runs, the nearest one (`nearest_fixture`).

mod helpers;
mod nearest_fixture;

use self::nearest_fixture::{ClassRead, ClassReads};
use super::attribute_store::{
    Alone, AroundStores, AttributeStore, read_alone, with_own_imports, without_attribute_stores,
};
use super::fixtures::conftest_chain;
use super::module_constants::mentions_identifier;
use super::owners_tests::decorator_names;
use super::source_utils::text_for_range;
use super::static_limits::text_has_mocked_module;
use super::{PythonImport, PythonTest};
use rayon::prelude::*;
use rustpython_parser::ast::{Constant, Expr, Ranged, Stmt};
use rustpython_parser::text_size::TextRange;
use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

/// Names a `usefixtures` mark with a non-literal argument may request: every
/// substituting fixture in scope is then reachable.
pub(super) const ANY_FIXTURE: &str = "*";

/// Setup hooks a class runs around each test (`unittest` and xunit styles).
const CLASS_SETUP_HOOKS: [&str; 8] = [
    "setUp",
    "setUpClass",
    "asyncSetUp",
    "setup_method",
    "setup_class",
    "setup",
    "asyncSetUpClass",
    "setUpTestData",
];

/// Setup hooks a module runs around its tests.
const MODULE_SETUP_HOOKS: [&str; 5] = [
    "setup_module",
    "setUpModule",
    "setup_function",
    "setup",
    "asyncSetUpModule",
];

/// The entry of `skipping_classes` for the tests outside any class: pytest runs
/// `setup_function` for those alone.
const NO_CLASS: &str = "";

/// The entry of `skipping_classes` for a hook that nothing in its file calls:
/// it skips once a conftest above names it (`request.instance.setUp()`). A
/// conftest lists the hooks that it names the same way, under [`NO_CLASS`].
fn uncalled_hook(hook: &str, class: &str) -> String {
    format!("{hook} {class}")
}

/// Which framework runs the tests of a class, as far as its header tells.
#[derive(Clone, Copy, PartialEq, Eq)]
enum ClassRunner {
    /// `class TestA:`, which pytest runs by itself.
    Pytest,
    /// `class A(unittest.TestCase):`.
    TestCase,
    /// Any other base may bring any hook.
    Unknown,
}

impl ClassRunner {
    fn of(
        class: &rustpython_parser::ast::StmtClassDef,
        source: &str,
        imports: &[PythonImport],
    ) -> Self {
        if !class.keywords.is_empty() {
            return Self::Unknown;
        }
        // A name that a second import or a class of the file also binds may
        // stand for another base.
        let named = |module: &str, name: &str, local: &str| {
            let mut bound = imports
                .iter()
                .filter(|import| import.alias == local)
                .peekable();
            bound.peek().is_some()
                && bound.all(|import| import.source_module == module && import.imported == name)
                && !source.contains(&format!("class {local}("))
                && !source.contains(&format!("class {local}:"))
        };
        match class.bases.as_slice() {
            // Another name is collected only through a class that extends it.
            [] if class.name.starts_with("Test") => Self::Pytest,
            [Expr::Name(base)] if named("unittest", "TestCase", base.id.as_str()) => Self::TestCase,
            [Expr::Attribute(base)]
                if base.attr.as_str() == "TestCase"
                    && matches!(base.value.as_ref(), Expr::Name(module)
                        if module.id.as_str() == "unittest") =>
            {
                Self::TestCase
            }
            _ => Self::Unknown,
        }
    }

    /// Whether a skip in the hook `name` keeps the tests of the class from
    /// running (#21955). `setup` and `asyncSetUpClass` are hooks of no current
    /// framework.
    fn runs(self, name: &str) -> bool {
        match name {
            "setup_method" | "setup_class" => true,
            "setUp" | "setUpClass" => self != Self::Pytest,
            "asyncSetUp" | "setUpTestData" => self == Self::Unknown,
            _ => false,
        }
    }
}

/// One fixture def of a file, at module level or in a class.
#[cfg_attr(test, derive(Default))]
#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub(super) struct SubstitutionFixture {
    /// Public name and bound name (they differ under `name=`).
    names: Vec<String>,
    /// The class that defines it; only that class's tests can reach it.
    class: Option<String>,
    autouse: bool,
    /// Its text uses a substitution form.
    patches: bool,
    /// The attribute stores it makes, when it substitutes in no other way;
    /// `patches` is then set as well.
    #[serde(default)]
    stores: Vec<AttributeStore>,
    /// The attribute stores it makes when `patches` is not set (#21099).
    #[serde(default)]
    indirect_stores: Vec<AttributeStore>,
    /// Fixtures it requests, by parameter or `usefixtures`.
    requests: Vec<String>,
    /// Its body skips unconditionally before it yields or returns (#17964).
    #[serde(default)]
    skips: bool,
    /// pytest collects this definition and the read has all it requests
    /// (#17964): no later statement of its scope rebinds its name, no second
    /// decorator wraps it and it asks for no fixture through `request`.
    #[serde(default)]
    stands: bool,
}

impl SubstitutionFixture {
    /// The name a test requests it by, which `name=` changes; [`ANY_FIXTURE`]
    /// when that value is not a literal.
    fn public_name(&self) -> &str {
        self.names.last().map_or(ANY_FIXTURE, String::as_str)
    }
}

/// A `usefixtures` mark and where it applies.
#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub(super) struct UseFixturesMark {
    /// `None` for `pytestmark`, a class name, or a qualified test name.
    target: MarkTarget,
    names: Vec<String>,
}

#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
enum MarkTarget {
    Module,
    Class(String),
    Test(String),
}

/// What one file contributes to the substitution read.
#[derive(Clone, Debug, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub(super) struct SubstitutionScope {
    fixtures: Vec<SubstitutionFixture>,
    /// Top-level code, a module setup hook or a `pytest_*` hook substitutes:
    /// every test of this file, or below this conftest, runs under it.
    ambient: bool,
    /// The attribute stores such code makes, where it substitutes in no
    /// other way.
    #[serde(default)]
    ambient_stores: Vec<AttributeStore>,
    /// Whether such code substitutes in another way.
    #[serde(default)]
    ambient_other: bool,
    /// The attribute stores such code makes where `ambient` does not count it
    /// (#21099).
    #[serde(default)]
    ambient_indirect: Vec<AttributeStore>,
    /// Classes whose decorators or setup hooks substitute.
    patching_classes: Vec<String>,
    /// The attribute stores of the setup hooks of the other classes (#21099).
    #[serde(default)]
    class_indirect: Vec<(String, AttributeStore)>,
    /// Whether anything of this file can read an attribute it stores.
    #[serde(default)]
    alone: Alone,
    marks: Vec<UseFixturesMark>,
    /// A module setup hook or `pytest_runtest_setup` skips unconditionally:
    /// no test of this file, or below this conftest, runs its body (#17964).
    #[serde(default)]
    ambient_skip: bool,
    /// Classes whose own setup hook skips unconditionally (#17964), and
    /// [`NO_CLASS`] when `setup_function` does. [`uncalled_hook`] entries wait
    /// for a conftest that names the hook.
    #[serde(default)]
    skipping_classes: Vec<String>,
    /// Names the module may bind to a fixture the read does not collect
    /// (#17964).
    #[serde(default)]
    unread: BTreeSet<String>,
    /// How much of each class the read has (#17964).
    #[serde(default)]
    classes: ClassReads,
}

impl SubstitutionScope {
    /// The scope of a file this could not parse.
    pub(super) fn unparsed() -> Self {
        Self {
            alone: Alone::No,
            ..Self::default()
        }
    }

    fn add_ambient(&mut self, read: Substitutes) {
        match read {
            Substitutes::No(stores) => self.ambient_indirect.extend(stores),
            Substitutes::Stores(stores) => {
                self.ambient = true;
                self.ambient_stores.extend(stores);
            }
            Substitutes::Otherwise => {
                self.ambient = true;
                self.ambient_other = true;
            }
        }
    }
}

/// How a piece of code substitutes.
enum Substitutes {
    /// In no form [`text_substitutes`] reads. It may still store attributes.
    No(Vec<AttributeStore>),
    /// Only through these attribute stores.
    Stores(Vec<AttributeStore>),
    /// In another form, or in one this does not read.
    Otherwise,
}

/// Read how `text`, whose statements are `body`, substitutes.
fn read_substitutes(
    source: &str,
    module_imports: &[PythonImport],
    decorators: &[String],
    text: &str,
    base: usize,
    body: &[Stmt],
) -> Substitutes {
    let imports = with_own_imports(module_imports, body);
    let (stores, rest) = without_attribute_stores(source, text, base, body, &imports);
    if !text_substitutes(decorators, text, module_imports) {
        Substitutes::No(stores)
    } else if stores.is_empty() || text_substitutes(decorators, &rest, &imports) {
        Substitutes::Otherwise
    } else {
        Substitutes::Stores(stores)
    }
}

/// Read one file's fixtures, hooks and marks.
pub(super) fn collect_substitution_scope(
    source: &str,
    statements: &[Stmt],
    module_imports: &[PythonImport],
    is_conftest: bool,
) -> SubstitutionScope {
    let aliases = fixture_aliases(module_imports);
    let ctx = ReadContext {
        source,
        imports: module_imports,
        module: statements,
        aliases: &aliases,
        is_conftest,
    };
    let is_fixture = |decorators: &[Expr]| fixture_decorator(decorators, &aliases).is_some();
    let stands = nearest_fixture::definitions_that_stand(
        source,
        statements,
        nearest_fixture::global_names(statements),
    );
    let mut scope = SubstitutionScope {
        unread: nearest_fixture::unread_names(source, statements, is_fixture),
        alone: read_alone(statements, is_conftest),
        ..SubstitutionScope::default()
    };
    let mut classes_seen = BTreeSet::new();
    let defs: Vec<&str> = statements
        .iter()
        .filter_map(|stmt| match stmt {
            Stmt::FunctionDef(function) => Some(function.name.as_str()),
            _ => None,
        })
        .collect();
    let redefined = nearest_fixture::redefined_later(statements);
    for ((stmt, stands), redefined) in statements.iter().zip(stands).zip(redefined) {
        match stmt {
            Stmt::FunctionDef(function) => read_function(
                &ctx,
                FunctionShape {
                    range: stmt.range(),
                    name: function.name.as_str(),
                    decorators: &function.decorator_list,
                    args: &function.args,
                    body: &function.body,
                    stands,
                    redefined,
                },
                None,
                &mut scope,
            ),
            Stmt::AsyncFunctionDef(function) => read_function(
                &ctx,
                FunctionShape {
                    range: stmt.range(),
                    name: function.name.as_str(),
                    decorators: &function.decorator_list,
                    args: &function.args,
                    body: &function.body,
                    stands,
                    redefined,
                },
                None,
                &mut scope,
            ),
            Stmt::ClassDef(class) => {
                let name = class.name.to_string();
                let runner = ClassRunner::of(class, source, module_imports);
                let header = decorators_text(source, &class.decorator_list);
                if text_substitutes(
                    &decorator_names(&class.decorator_list),
                    &header,
                    module_imports,
                ) {
                    scope.patching_classes.push(name.clone());
                }
                let mark_names = usefixtures_names(&class.decorator_list, source);
                if !mark_names.is_empty() {
                    scope.marks.push(UseFixturesMark {
                        target: MarkTarget::Class(name.clone()),
                        names: mark_names,
                    });
                }
                if classes_seen.insert(name.clone()) && stands {
                    let read =
                        if nearest_fixture::class_has_only_its_own_members(class, module_imports) {
                            ClassRead::Whole(nearest_fixture::unread_names(
                                source,
                                &class.body,
                                is_fixture,
                            ))
                        } else {
                            ClassRead::Extended
                        };
                    scope.classes.insert(name.clone(), read);
                } else {
                    scope.classes.remove(&name);
                }
                let members_stand =
                    nearest_fixture::definitions_that_stand(source, &class.body, BTreeSet::new());
                let members_redefined = nearest_fixture::redefined_later(&class.body);
                for ((member, stands), redefined) in
                    class.body.iter().zip(members_stand).zip(members_redefined)
                {
                    match member {
                        Stmt::FunctionDef(function) => read_function(
                            &ctx,
                            FunctionShape {
                                range: member.range(),
                                name: function.name.as_str(),
                                decorators: &function.decorator_list,
                                args: &function.args,
                                body: &function.body,
                                stands,
                                redefined,
                            },
                            Some((&name, runner)),
                            &mut scope,
                        ),
                        Stmt::AsyncFunctionDef(function) => read_function(
                            &ctx,
                            FunctionShape {
                                range: member.range(),
                                name: function.name.as_str(),
                                decorators: &function.decorator_list,
                                args: &function.args,
                                body: &function.body,
                                stands,
                                redefined,
                            },
                            Some((&name, runner)),
                            &mut scope,
                        ),
                        _ => {}
                    }
                }
            }
            Stmt::Import(_) | Stmt::ImportFrom(_) => {}
            other => {
                let text = text_for_range(source, other.range());
                let names = usefixtures_names_in_text(&text);
                if !names.is_empty() {
                    scope.marks.push(UseFixturesMark {
                        target: MarkTarget::Module,
                        names,
                    });
                }
                // `Mod.attr = stand_in` where `stand_in` is a plain `def` of
                // this same file spells its replacement in the test module
                // itself (never a conftest, which the test does not spell); the
                // existing replaced-owner reading classifies it
                // (RIPR-SPEC-0108 pins that class), so only the other
                // substitution forms count as ambient here.
                let spelled =
                    !is_conftest && spelled_standin_assignment(other, &defs, module_imports);
                if spelled {
                    if text_substitutes_except_attribute(&text, module_imports) {
                        scope.add_ambient(Substitutes::Otherwise);
                    }
                } else {
                    scope.add_ambient(read_substitutes(
                        source,
                        module_imports,
                        &[],
                        &text,
                        usize::from(other.range().start()),
                        std::slice::from_ref(other),
                    ));
                }
            }
        }
    }
    if is_conftest {
        let hooks = CLASS_SETUP_HOOKS.iter().chain(&MODULE_SETUP_HOOKS);
        scope.skipping_classes.extend(
            hooks
                .filter(|hook| named_outside_its_def(source, hook))
                .map(|hook| uncalled_hook(hook, NO_CLASS)),
        );
    }
    // A class's setup hook or a fixture it defines patching marks the class;
    // `read_function` records those on `patching_classes` and `fixtures`.
    scope.patching_classes.sort();
    scope.patching_classes.dedup();
    scope.skipping_classes.sort();
    scope.skipping_classes.dedup();
    helpers::follow_helpers(source, statements, module_imports, is_conftest, &mut scope);
    scope
}

/// The classes of a module whose decorators or setup hooks substitute.
pub(super) fn patching_classes(
    source: &str,
    statements: &[Stmt],
    module_imports: &[PythonImport],
) -> Vec<String> {
    collect_substitution_scope(source, statements, module_imports, false).patching_classes
}

/// Whether the file names a hook anywhere but in a `def` of it. A hook that no
/// framework calls may still run through another one (`setup_method` calling
/// `self.setUp()`, or `setup_module = setup`), so its skip then counts for the
/// whole class or file. A mention in a comment or a string counts too.
fn named_outside_its_def(source: &str, name: &str) -> bool {
    let is_word = |character: char| character.is_alphanumeric() || character == '_';
    source.match_indices(name).any(|(at, _)| {
        let before = source.get(..at).unwrap_or_default();
        let after = source.get(at + name.len()..).unwrap_or_default();
        !before.ends_with(is_word)
            && !after.starts_with(is_word)
            && !before
                .strip_suffix([' ', '\t'])
                .is_some_and(|before| before.trim_end_matches([' ', '\t']).ends_with("def"))
    })
}

struct ReadContext<'a> {
    source: &'a str,
    imports: &'a [PythonImport],
    module: &'a [Stmt],
    aliases: &'a [String],
    is_conftest: bool,
}

struct FunctionShape<'a> {
    range: TextRange,
    name: &'a str,
    decorators: &'a [Expr],
    args: &'a rustpython_parser::ast::Arguments,
    body: &'a [Stmt],
    /// Nothing later in its suite rebinds its name.
    stands: bool,
    /// A later `def` of its suite takes its name, so the runner never calls
    /// this one as a hook.
    redefined: bool,
}

fn read_function(
    ctx: &ReadContext<'_>,
    function: FunctionShape<'_>,
    class: Option<(&str, ClassRunner)>,
    scope: &mut SubstitutionScope,
) {
    let ReadContext {
        source,
        imports: module_imports,
        module,
        aliases,
        is_conftest,
    } = *ctx;
    let FunctionShape {
        range,
        name,
        decorators,
        args,
        body,
        stands,
        redefined,
    } = function;
    let skips = super::test_activation::body_skips_unconditionally(
        body,
        &parameter_names(args),
        module_imports,
        module,
    );
    // A def's range starts at `def`; its decorators come first.
    let start = decorators
        .iter()
        .map(|decorator| decorator.range().start())
        .chain(std::iter::once(range.start()))
        .min()
        .unwrap_or_else(|| range.start());
    let text = text_for_range(source, TextRange::new(start, range.end()));
    let names = decorator_names(decorators);
    let substitutes = read_substitutes(
        source,
        module_imports,
        &names,
        &text,
        usize::from(start),
        body,
    );
    let patches = !matches!(substitutes, Substitutes::No(_));
    let mark_names = usefixtures_names(decorators, source);
    if let Some(decorator) = fixture_decorator(decorators, aliases) {
        let decorator_text = text_for_range(source, decorator.range()).replace(' ', "");
        let mut public = vec![name.to_string()];
        if let Some(renamed) = renamed_to(decorator) {
            public.push(renamed);
        } else if decorator_text.contains("name=") {
            // A non-literal `name=`: the public name is unknown, so the
            // fixture answers to every request.
            public.push(ANY_FIXTURE.to_string());
        }
        let mut requests = parameter_names(args);
        requests.extend(mark_names);
        let (stores, indirect_stores) = match substitutes {
            Substitutes::No(stores) => (Vec::new(), stores),
            Substitutes::Stores(stores) => (stores, Vec::new()),
            Substitutes::Otherwise => (Vec::new(), Vec::new()),
        };
        scope.fixtures.push(SubstitutionFixture {
            names: public,
            class: class.map(|(class, _)| class.to_string()),
            autouse: decorator_text.contains("autouse=")
                && !decorator_text.contains("autouse=False"),
            patches,
            stores,
            indirect_stores,
            requests,
            skips,
            stands: stands && decorators.len() == 1 && !text.contains("getfixturevalue"),
        });
        return;
    }
    if !mark_names.is_empty() {
        scope.marks.push(UseFixturesMark {
            target: MarkTarget::Test(match class {
                Some((class, _)) => format!("{class}.{name}"),
                None => name.to_string(),
            }),
            names: mark_names,
        });
    }
    match class {
        Some((class, runner)) => {
            if CLASS_SETUP_HOOKS.contains(&name) {
                match substitutes {
                    Substitutes::No(stores) => scope
                        .class_indirect
                        .extend(stores.into_iter().map(|store| (class.to_string(), store))),
                    _ => scope.patching_classes.push(class.to_string()),
                }
            }
            if skips && !redefined {
                if runner.runs(name)
                    || CLASS_SETUP_HOOKS.contains(&name) && named_outside_its_def(source, name)
                {
                    scope.skipping_classes.push(class.to_string());
                } else if CLASS_SETUP_HOOKS.contains(&name) {
                    scope.skipping_classes.push(uncalled_hook(name, class));
                }
            }
        }
        None => {
            // A `pytest_*` hook can run around every test below a conftest;
            // a module setup hook around every test of the file.
            if name.starts_with("pytest_") || MODULE_SETUP_HOOKS.contains(&name) {
                scope.add_ambient(substitutes);
            }
            // pytest reads `pytest_*` hooks in a conftest and module setup
            // hooks in the module they set up, never the other way round.
            if skips
                && !redefined
                && if is_conftest {
                    name == "pytest_runtest_setup"
                } else {
                    matches!(name, "setup_module" | "setUpModule")
                        || MODULE_SETUP_HOOKS.contains(&name) && named_outside_its_def(source, name)
                }
            {
                scope.ambient_skip = true;
            } else if skips && !redefined && !is_conftest && MODULE_SETUP_HOOKS.contains(&name) {
                scope.skipping_classes.push(uncalled_hook(name, NO_CLASS));
            }
            if skips && !redefined && !is_conftest && name == "setup_function" {
                scope.skipping_classes.push(NO_CLASS.to_string());
            }
        }
    }
}

fn parameter_names(args: &rustpython_parser::ast::Arguments) -> Vec<String> {
    args.posonlyargs
        .iter()
        .chain(args.args.iter())
        .chain(args.kwonlyargs.iter())
        .map(|arg| arg.def.arg.to_string())
        .filter(|name| !matches!(name.as_str(), "self" | "cls" | "request"))
        .collect()
}

fn decorators_text(source: &str, decorators: &[Expr]) -> String {
    decorators
        .iter()
        .map(|decorator| text_for_range(source, decorator.range()))
        .collect::<Vec<_>>()
        .join("\n")
}

pub(super) fn fixture_decorator<'a>(
    decorators: &'a [Expr],
    aliases: &[String],
) -> Option<&'a Expr> {
    decorators.iter().find(|decorator| {
        decorator_names(std::slice::from_ref(*decorator))
            .iter()
            .any(|decorator_name| is_fixture_decorator_name(decorator_name, aliases))
    })
}

fn is_fixture_decorator_name(name: &str, aliases: &[String]) -> bool {
    name == "fixture" || name.ends_with(".fixture") || aliases.iter().any(|alias| alias == name)
}

pub(super) fn fixture_aliases(imports: &[PythonImport]) -> Vec<String> {
    imports
        .iter()
        .filter(|import| {
            matches!(import.source_module.as_str(), "pytest" | "pytest_asyncio")
                && import.imported == "fixture"
        })
        .map(|import| import.alias.clone())
        .collect()
}

/// The literal `name="x"` keyword of a fixture decorator.
pub(super) fn renamed_to(decorator: &Expr) -> Option<String> {
    let Expr::Call(call) = decorator else {
        return None;
    };
    call.keywords.iter().find_map(|keyword| {
        let arg = keyword.arg.as_ref()?;
        if arg.as_str() != "name" {
            return None;
        }
        match &keyword.value {
            Expr::Constant(constant) => match &constant.value {
                Constant::Str(text) => Some(text.clone()),
                _ => None,
            },
            _ => None,
        }
    })
}

/// Names the `usefixtures` marks among `decorators` request; a non-literal
/// argument requests [`ANY_FIXTURE`].
fn usefixtures_names(decorators: &[Expr], source: &str) -> Vec<String> {
    let mut names = Vec::new();
    for decorator in decorators {
        names.extend(usefixtures_names_in_text(&text_for_range(
            source,
            decorator.range(),
        )));
    }
    names
}

fn usefixtures_names_in_text(text: &str) -> Vec<String> {
    let mut names = Vec::new();
    let mut rest = text;
    while let Some(at) = rest.find("usefixtures(") {
        let after = &rest[at + "usefixtures(".len()..];
        let end = after.find(')').unwrap_or(after.len());
        let args = &after[..end];
        let mut remainder = String::new();
        let mut quote: Option<char> = None;
        let mut current = String::new();
        for ch in args.chars() {
            match quote {
                Some(open) if ch == open => {
                    names.push(std::mem::take(&mut current));
                    quote = None;
                }
                Some(_) => current.push(ch),
                None if ch == '"' || ch == '\'' => quote = Some(ch),
                None if ch == ',' || ch.is_whitespace() => {}
                None => remainder.push(ch),
            }
        }
        if !remainder.is_empty() || quote.is_some() {
            names.push(ANY_FIXTURE.to_string());
        }
        rest = &after[end..];
    }
    // `usefixtures` named without a call (`mark.usefixtures` alone) or any
    // shape the scan above did not read.
    if names.is_empty() && mentions_identifier(text, "usefixtures") {
        names.push(ANY_FIXTURE.to_string());
    }
    names
}

/// Whether `text` uses a substitution form: the test-body forms the
/// `mocked_module` limit reads, plus the forms a fixture or hook uses to
/// replace a module attribute without a mock library.
fn text_substitutes(decorators: &[String], text: &str, imports: &[PythonImport]) -> bool {
    text_has_mocked_module(decorators, text, imports)
        || ["setattr", "reload"]
            .iter()
            .any(|name| call_at_name_boundary(text, name))
        || text.contains("patch.dict(")
        || text.contains("sys.modules")
        || text.contains("__dict__")
        || assigns_imported_attribute(text, imports)
}

/// Whether `text` uses a substitution form other than assigning an attribute
/// of an imported name.
fn text_substitutes_except_attribute(text: &str, imports: &[PythonImport]) -> bool {
    let attribute_lines_removed: String = text
        .lines()
        .filter(|line| !assigns_imported_attribute(line, imports))
        .collect::<Vec<_>>()
        .join("\n");
    text_substitutes(&[], &attribute_lines_removed, imports)
}

/// A top-level `Imported.attr = name` whose value is a plain module-level
/// `def` of the same file.
fn spelled_standin_assignment(stmt: &Stmt, defs: &[&str], imports: &[PythonImport]) -> bool {
    let Stmt::Assign(assign) = stmt else {
        return false;
    };
    let [Expr::Attribute(target)] = assign.targets.as_slice() else {
        return false;
    };
    let Expr::Name(root) = target.value.as_ref() else {
        return false;
    };
    let Expr::Name(value) = assign.value.as_ref() else {
        return false;
    };
    imports
        .iter()
        .any(|import| import.alias == root.id.as_str())
        && defs.contains(&value.id.as_str())
}

/// `name(` where `name` starts at an identifier boundary or follows a dot.
fn call_at_name_boundary(text: &str, name: &str) -> bool {
    text.match_indices(name).any(|(idx, _)| {
        // Python allows whitespace between a callee and its parenthesis.
        let rest = text[idx + name.len()..].trim_start_matches([' ', '\t']);
        rest.starts_with('(')
            && !text[..idx]
                .chars()
                .next_back()
                .is_some_and(|ch| crate::analysis::is_name_letter(ch) || ch == '_')
    })
}

/// A line assigning an attribute of an imported name (`calc.price = fake`).
fn assigns_imported_attribute(text: &str, imports: &[PythonImport]) -> bool {
    text.lines().any(|line| {
        let line = line.trim();
        let Some(eq) = line.find('=') else {
            return false;
        };
        let after = line[eq + 1..].chars().next();
        let before = line[..eq].chars().next_back();
        if after == Some('=') || matches!(before, Some('=' | '!' | '<' | '>')) {
            return false;
        }
        let target = line[..eq].trim_end_matches(|ch: char| "+-*/%&|^@:".contains(ch));
        let target = target.trim();
        let Some((root, _)) = target.split_once('.') else {
            return false;
        };
        // `import p.m` binds `p`, so `p.m.Account.__init__ = ...` writes
        // through that import as well (#21435 review).
        target
            .chars()
            .all(|ch| crate::analysis::is_name_letter(ch) || ch == '_' || ch == '.')
            && imports
                .iter()
                .any(|import| import.alias == root || import.alias.split('.').next() == Some(root))
    })
}

/// Set `fixture_substitution` on every test that runs under a fixture, hook
/// or setup that substitutes: see the module documentation for what counts as
/// reachable.
pub(super) fn apply_fixture_substitution(
    tests: &mut [PythonTest],
    scopes: &BTreeMap<PathBuf, SubstitutionScope>,
    mut is_unreadable_conftest: impl FnMut(&Path) -> bool,
) {
    for test in tests.iter_mut() {
        // A chain conftest that exists but was never read (capped, excluded
        // or unreadable) may hold a patching autouse fixture: fail closed.
        let unread = conftest_chain(&test.file).any(|conftest| is_unreadable_conftest(&conftest));
        // An inherited test runs under the module that writes its body and
        // under the one that collects it (`imported_mixins.rs`, #17852).
        let mut reach = Substitution {
            other: unread,
            ..Substitution::default()
        };
        if !scopes.is_empty() {
            for file in std::iter::once(&test.file).chain(&test.collected_from) {
                read_substitution(test, file, scopes, &mut reach);
            }
        }
        if !reach.other && !reach.around.plain.is_empty() {
            reach.around.alone = stores_stand_alone(test, scopes);
        }
        let rebinding = &mut test.constant_rebinding;
        rebinding.fixture_substitution = reach.other || !reach.around.plain.is_empty();
        rebinding.around_stores = if reach.other {
            AroundStores::default()
        } else {
            reach.around
        };
    }
    if scopes.is_empty() {
        return;
    }
    // #17964: a fixture or setup hook the test runs under that skips
    // before the body runs controls the test like a skip mark does. The
    // runner applies those of the module that collects an inherited test,
    // not those of the module that writes it. Each test follows its own
    // fixtures, so the workers share them.
    tests.par_iter_mut().for_each(|test| {
        if runs_under_a_skip(test, test.collected_file(), scopes) {
            test.activation_controls
                .push(super::test_activation::collection_control(
                    SETUP_SKIP,
                    super::test_activation::DeclarationSite::Function,
                ));
        }
    });
}

/// What the file of `test` imports beside the known library modules, when
/// neither it nor a conftest above it can read an attribute they store
/// (`attribute_store::read_alone`). A class may inherit its runner and a
/// fixture this does not see may read the attribute, so a test with either
/// answers no.
fn stores_stand_alone(
    test: &PythonTest,
    scopes: &BTreeMap<PathBuf, SubstitutionScope>,
) -> Option<Vec<String>> {
    if test.qualified_name.contains('.')
        || test.collected_from.is_some()
        || !test
            .fixtures
            .iter()
            .all(|name| test.takes_parametrize_value(name))
    {
        return None;
    }
    let conftests_stand = conftest_chain(&test.file)
        .filter_map(|file| scopes.get(&file))
        .all(|scope| matches!(&scope.alone, Alone::Yes(imports) if imports.is_empty()));
    match &scopes.get(&test.file)?.alone {
        Alone::Yes(imports) if conftests_stand => Some(imports.clone()),
        _ => None,
    }
}

/// The activation control a skipping fixture or setup hook applies.
const SETUP_SKIP: &str = "skip raised in a fixture or setup hook";

/// Whether a fixture, hook or setup the test runs under skips it (#17964).
fn runs_under_a_skip(
    test: &PythonTest,
    file: &Path,
    scopes: &BTreeMap<PathBuf, SubstitutionScope>,
) -> bool {
    let chain: Vec<&SubstitutionScope> = std::iter::once(file.to_path_buf())
        .chain(conftest_chain(file))
        .filter_map(|file| scopes.get(&file))
        .collect();
    if chain.is_empty() {
        return false;
    }
    if chain.iter().any(|scope| scope.ambient_skip) {
        return true;
    }
    let own = scopes.get(file);
    let class = test.qualified_name.rsplit_once('.').map(|(class, _)| class);
    if let Some(own) = own
        && own
            .skipping_classes
            .iter()
            .any(|listed| listed == class.unwrap_or(NO_CLASS))
    {
        return true;
    }
    if let Some(own) = own
        && own.skipping_classes.iter().any(|entry| {
            entry.split_once(' ').is_some_and(|(hook, of)| {
                (of == NO_CLASS || class == Some(of))
                    && conftest_chain(file)
                        .filter_map(|conftest| scopes.get(&conftest))
                        .any(|scope| {
                            scope
                                .skipping_classes
                                .contains(&uncalled_hook(hook, NO_CLASS))
                        })
            })
        })
    {
        return true;
    }
    nearest_fixture::runs_a_skipping_fixture(test, &chain, own.is_some())
}

/// What the fixtures, hooks and setup a test runs under substitute.
#[derive(Default)]
struct Substitution {
    /// Anything that is not an attribute store.
    other: bool,
    around: AroundStores,
}

/// `stores` with the file they are in.
fn located<'a>(
    file: &'a Path,
    stores: &'a [AttributeStore],
) -> impl Iterator<Item = (PathBuf, AttributeStore)> + 'a {
    stores
        .iter()
        .map(move |store| (file.to_path_buf(), store.clone()))
}

fn read_substitution(
    test: &PythonTest,
    file: &Path,
    scopes: &BTreeMap<PathBuf, SubstitutionScope>,
    reach: &mut Substitution,
) {
    let (files, chain): (Vec<PathBuf>, Vec<&SubstitutionScope>) =
        std::iter::once(file.to_path_buf())
            .chain(conftest_chain(file))
            .filter_map(|file| scopes.get(&file).map(|scope| (file, scope)))
            .unzip();
    for (file, scope) in files.iter().zip(&chain) {
        reach.other |= scope.ambient_other;
        let around = &mut reach.around;
        around.plain.extend(located(file, &scope.ambient_stores));
        around
            .indirect
            .extend(located(file, &scope.ambient_indirect));
    }
    let class = test
        .qualified_name
        .rsplit_once('.')
        .map(|(class, _)| class.to_string());
    let own = scopes.get(file);
    if let (Some(class), Some(own)) = (&class, own)
        && own
            .patching_classes
            .iter()
            .any(|patching| patching == class)
    {
        reach.other = true;
    }
    if let (Some(class), Some(own)) = (&class, own) {
        reach.around.indirect.extend(
            own.class_indirect
                .iter()
                .filter(|(storing, _)| storing == class)
                .map(|(_, store)| (file.to_path_buf(), store.clone())),
        );
    }
    if reach.other {
        return;
    }
    // Fixtures the test is built on: autouse ones in reach, its parameters
    // and the `usefixtures` marks that apply to it.
    let reaches = |fixture: &SubstitutionFixture, in_own_file: bool| match &fixture.class {
        None => true,
        Some(owner) => in_own_file && class.as_deref() == Some(owner.as_str()),
    };
    let mut wanted: Vec<String> = test
        .fixtures
        .iter()
        .filter(|name| !test.direct_parametrized.contains(name))
        .cloned()
        .collect();
    for (index, scope) in chain.iter().enumerate() {
        let in_own_file = own.is_some_and(|own| std::ptr::eq(own, *scope)) && index == 0;
        for fixture in &scope.fixtures {
            if fixture.autouse && reaches(fixture, in_own_file) {
                wanted.push(fixture.names[0].clone());
            }
        }
    }
    // A module-level `pytestmark` in a chain conftest applies to every test
    // below it; class and test targets only exist in the test's own file.
    for scope in &chain {
        let is_own = own.is_some_and(|own| std::ptr::eq(own, *scope));
        for mark in &scope.marks {
            let applies = match &mark.target {
                MarkTarget::Module => true,
                MarkTarget::Class(name) => is_own && class.as_deref() == Some(name.as_str()),
                MarkTarget::Test(name) => is_own && *name == test.qualified_name,
            };
            if applies {
                wanted.extend(mark.names.iter().cloned());
            }
        }
    }
    let mut seen: Vec<String> = Vec::new();
    while let Some(name) = wanted.pop() {
        if seen.contains(&name) {
            continue;
        }
        seen.push(name.clone());
        for (index, scope) in chain.iter().enumerate() {
            let in_own_file = index == 0 && own.is_some_and(|own| std::ptr::eq(own, *scope));
            for fixture in &scope.fixtures {
                let answers = name == ANY_FIXTURE
                    || fixture
                        .names
                        .iter()
                        .any(|candidate| *candidate == name || candidate == ANY_FIXTURE);
                if !answers || !reaches(fixture, in_own_file) {
                    continue;
                }
                reach.other |= fixture.patches && fixture.stores.is_empty();
                let around = &mut reach.around;
                around.plain.extend(located(&files[index], &fixture.stores));
                around
                    .indirect
                    .extend(located(&files[index], &fixture.indirect_stores));
                wanted.extend(fixture.requests.iter().cloned());
            }
        }
    }
}

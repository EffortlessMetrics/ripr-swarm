//! Collection rules pytest reads from outside the test file.
//!
//! A test pytest never collects does not run, so its assertion is no evidence
//! about the changed behavior. Two project-level sources decide that, and both
//! are evaluated here so a skipped-at-collection test gets the
//! `test_activation_unestablished` limit. Unlike an unconditional
//! `@pytest.mark.skip`, which provably never runs and so leaves a gap, a
//! command line naming the file can bypass these rules, so they stay
//! unestablished:
//!
//! - `conftest.py` `collect_ignore` / `collect_ignore_glob`, relative to the
//!   conftest's directory;
//! - the pytest configuration of a directory (`pytest.ini`, `.pytest.ini`,
//!   `tox.ini` `[pytest]`, `setup.cfg` `[tool:pytest]`, `pyproject.toml`
//!   `[tool.pytest.ini_options]` / `[tool.pytest]`, `pytest.toml`): the
//!   options `python_files`, `python_classes`, `python_functions`,
//!   `testpaths`, `norecursedirs` and `--ignore` / `--ignore-glob` in
//!   `addopts`.
//!
//! The reading is parse-everything-or-refuse. A form this module cannot
//! evaluate (an unterminated quote, a character class, a computed
//! `collect_ignore`, a collection hook, an unreadable or unparsable file,
//! `-o`/`-c`/`--rootdir` in `addopts`) marks the whole directory scope
//! `unevaluated`, which withholds credit. Credit is never kept by default when
//! configuration exists in a shape that is not understood.
//!
//! Within one directory, pytest selects a single inifile by precedence
//! (`pytest.toml` / `.pytest.toml` / `pytest.ini` / `.pytest.ini` even if
//! empty, then `pyproject.toml` with a pytest table, `tox.ini` `[pytest]`,
//! `setup.cfg` `[tool:pytest]`). Later files in that directory are ignored.
//! An unreadable or unparsable candidate, or `addopts` that rewrite the
//! config file (`-c`, `--rootdir`, `--config-file`), falls back to unioning
//! every present file so this pass only over-withholds. Every selected (or
//! unioned) config on a test file's directory chain still counts, because a
//! static read cannot know the invocation `rootdir`, and a test is excluded
//! when any of them excludes it.
//!
//! With no `python_files` option, a module must have a name a runner selects by
//! default, or be named by another file that can run it (`NamedModules::loads`,
//! #20122).
//!
//! `addopts` `-m` / `-k` expressions and a chain conftest's
//! `pytest_collection_modifyitems` hook are read by [`selection`] (#17966): a
//! test they deselect, or one whose selection cannot be settled, is withheld.
//!
//! Not modelled (credit is unchanged): the default `norecursedirs`,
//! `--deselect` selection, positional arguments given on the command line,
//! and plugins. Those are named limits of this pass, not claims that the
//! tests run.

mod selection;

use super::source_facts::parse_module_result;
use super::test_activation::{DeclarationSite, collection_control};
use super::{PythonFramework, PythonTest};
use crate::analysis::path_glob::{path_glob_matches, segment_glob_matches};
use rustpython_parser::ast::{self, Expr, Mod, Ranged, Stmt};
use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::path::{Path, PathBuf};
use std::sync::Arc;

use selection::{ChainFacts, Expression, FileMarks, ModifyItems, Verdict};

/// Largest configuration file this pass reads; a bigger one is unevaluated.
const MAX_CONFIG_BYTES: u64 = 1 << 20;

pub(super) const COLLECT_IGNORE: &str = "pytest.collection(collect_ignore)";
pub(super) const UNEVALUATED_CONFTEST: &str = "pytest.collection(unevaluated conftest)";
const UNEVALUATED_CONFIG: &str = "pytest.collection(unevaluated config)";
const PYTHON_FILES: &str = "pytest.collection(python_files)";
const PYTHON_CLASSES: &str = "pytest.collection(python_classes)";
const PYTHON_FUNCTIONS: &str = "pytest.collection(python_functions)";
const TESTPATHS: &str = "pytest.collection(testpaths)";
const NORECURSEDIRS: &str = "pytest.collection(norecursedirs)";
const IGNORE: &str = "pytest.collection(--ignore)";
/// No runner selects the module by its name (#17852, #20122).
const MODULE_NAME: &str = "pytest.collection(module name)";

/// Withhold credit from every test pytest's collection rules do not select,
/// or whose collection rules this pass cannot evaluate. `root` is the
/// workspace root `tests` paths are relative to; `sources` are the workspace's
/// Python files.
pub(super) fn apply_collection_config(
    tests: &mut [PythonTest],
    sources: &HashMap<PathBuf, String>,
    root: &Path,
) {
    let mut dirs: BTreeMap<PathBuf, Arc<DirRules>> = BTreeMap::new();
    let mut chains: BTreeMap<PathBuf, Vec<(PathBuf, Arc<DirRules>)>> = BTreeMap::new();
    let mut file_reasons: BTreeMap<PathBuf, Option<&'static str>> = BTreeMap::new();
    let mut file_marks: BTreeMap<PathBuf, FileMarks> = BTreeMap::new();
    let mut named = NamedModules::new(sources);
    let mut plain = PlainClasses::default();
    for test in tests.iter_mut() {
        // pytest applies `python_files` to the module that collects the
        // test, which an inherited test does not share (#17852).
        let collected = test.collected_file().to_path_buf();
        let chain = chains.entry(collected.clone()).or_insert_with(|| {
            let mut found: Vec<(PathBuf, Arc<DirRules>)> = collected
                .ancestors()
                .skip(1)
                .map(|dir| {
                    let rules = dirs
                        .entry(dir.to_path_buf())
                        .or_insert_with(|| Arc::new(DirRules::read(root, dir)))
                        .clone();
                    (dir.to_path_buf(), rules)
                })
                .collect();
            found.retain(|(_, rules)| !rules.is_empty());
            found
        });
        // `--runxfail` runs a condition-free `xfail` row as an ordinary case,
        // so the cases that leave it out are not the input set: keep the
        // table unread (#17845 review).
        if chain.iter().any(|(_, rules)| rules.may_run_xfail())
            && test
                .parametrize
                .as_ref()
                .is_some_and(|cases| cases.dropped_expected_failures)
        {
            test.parametrize = None;
        }
        let file_reason = *file_reasons.entry(collected.clone()).or_insert_with(|| {
            chain
                .iter()
                .find_map(|(dir, rules)| rules.file_exclusion(&relative_to(&collected, dir)))
        });
        let configured = file_reason.or_else(|| {
            chain
                .iter()
                .find_map(|(_, rules)| rules.test_exclusion(test))
        });
        // A configured exclusion says more than the module's name does.
        let reason = configured
            .or_else(|| {
                if !chain.iter().any(|(_, rules)| rules.selects_tests()) {
                    return None;
                }
                // The collecting module's marks: a test inherited from another
                // module is not among them, so its selection stays
                // unevaluated (its marks come from both files).
                let marks =
                    file_marks.entry(collected.clone()).or_insert_with(|| {
                        match read_source(root, &collected) {
                            Source::Text(text) => FileMarks::parse(&collected, &text),
                            Source::Missing | Source::Unreadable => FileMarks::unread(),
                        }
                    });
                let facts = ChainFacts {
                    added_marks: chain
                        .iter()
                        .filter_map(|(_, rules)| rules.conftest.as_ref())
                        .flat_map(|conftest| conftest.added_marks.iter().map(String::as_str))
                        .collect(),
                };
                chain.iter().find_map(|(dir, rules)| {
                    rules.selection_exclusion(test, &relative_to(&collected, dir), marks, &facts)
                })
            })
            .or_else(|| {
                (!test.doctest_example
                    && !module_name_selected(&collected, chain, || {
                        test.qualified_name.contains('.') && !plain.holds(sources, &collected, test)
                    })
                    && !named.loads(root, &collected, test))
                .then_some(MODULE_NAME)
            });
        if let Some(reason) = reason
            && !test
                .activation_controls
                .iter()
                .any(|control| control == &collection_control(reason, DeclarationSite::Module))
        {
            test.activation_controls
                .push(collection_control(reason, DeclarationSite::Module));
        }
    }
}

/// Whether a runner selects `file` by its name: pytest's `test_*.py` and
/// `*_test.py`, for a `unittest_class` also unittest's `test*.py`
/// (importable names only) and a package's `__init__.py`, or a `python_files`
/// option that every pytest section above the file sets, whose patterns
/// [`IniRules::file_exclusion`] then judges. A test in `tests/size_cases.py`
/// never runs, however exact its assertions are (#17852, #20122).
fn module_name_selected(
    file: &Path,
    chain: &[(PathBuf, Arc<DirRules>)],
    unittest_class: impl FnOnce() -> bool,
) -> bool {
    let stem = file_stem(file);
    let importable = stem.chars().all(|ch| ch.is_alphanumeric() || ch == '_');
    if stem.starts_with("test_") || stem.ends_with("_test") {
        return true;
    }
    // unittest collects `TestCase` classes only.
    if (stem == "__init__" || (stem.starts_with("test") && importable)) && unittest_class() {
        return true;
    }
    let mut sections = chain
        .iter()
        .flat_map(|(_, rules)| &rules.configs)
        .peekable();
    sections.peek().is_some() && sections.all(|section| section.python_files.is_some())
}

fn file_stem(file: &Path) -> &str {
    file.file_stem()
        .and_then(|stem| stem.to_str())
        .unwrap_or("")
}

/// Project files outside Python that may run a test module by naming it.
const RUN_FILES: [&str; 5] = [
    "Makefile",
    "noxfile.py",
    "pyproject.toml",
    "setup.cfg",
    "tox.ini",
];

/// Loader calls that run a module given only its name or the module itself.
const LOADER_CALLS: [&str; 3] = [
    "loadTestsFromModule",
    "loadTestsFromName",
    "loadTestsFromNames",
];

/// The words of one file, comments aside.
struct FileWords {
    all: BTreeSet<String>,
    /// The words on its `from ... import *` lines.
    star: BTreeSet<String>,
}

/// Files that may run a module no runner selects by name, read only when a
/// test sits in such a module.
struct NamedModules<'a> {
    sources: &'a HashMap<PathBuf, String>,
    python: BTreeMap<&'a Path, FileWords>,
    /// Module name to the workspace files that spell it.
    naming: BTreeMap<String, Vec<&'a Path>>,
    run_files: BTreeMap<PathBuf, Vec<FileWords>>,
}

impl<'a> NamedModules<'a> {
    fn new(sources: &'a HashMap<PathBuf, String>) -> Self {
        Self {
            sources,
            python: BTreeMap::new(),
            naming: BTreeMap::new(),
            run_files: BTreeMap::new(),
        }
    }

    /// Whether another file may run `test` by naming its module: a workspace
    /// Python file that names the module together with the test's class or
    /// function, a star import of it or a loader call (`from .size_cases
    /// import SizeTest`), or a [`RUN_FILES`] entry above it that names the
    /// module. A comment does not count. This keeps the prior reading; it
    /// does not establish that the test runs.
    fn loads(&mut self, root: &Path, file: &Path, test: &PythonTest) -> bool {
        let dir = file.parent().unwrap_or(Path::new(""));
        // A package's `__init__.py` is imported by the package's name.
        let module = match file_stem(file) {
            "__init__" => dir.file_name().and_then(|name| name.to_str()).unwrap_or(""),
            stem => stem,
        };
        let member = test
            .qualified_name
            .split('.')
            .next()
            .unwrap_or(&test.qualified_name);
        let sources = self.sources;
        let naming = self.naming.entry(module.to_string()).or_insert_with(|| {
            sources
                .iter()
                .filter(|(_, text)| text.contains(module))
                .map(|(path, _)| path.as_path())
                .collect()
        });
        for path in naming.iter().copied().filter(|path| *path != file) {
            let words = self.python.entry(path).or_insert_with(|| {
                words_of(sources.get(path).map(String::as_str).unwrap_or_default())
            });
            if words.star.contains(module)
                || (words.all.contains(module)
                    && (words.all.contains(member)
                        || LOADER_CALLS.iter().any(|call| words.all.contains(*call))))
            {
                return true;
            }
        }
        dir.ancestors().any(|above| {
            self.run_files
                .entry(above.to_path_buf())
                .or_insert_with(|| {
                    RUN_FILES
                        .iter()
                        .filter_map(|name| match read_source(root, &above.join(name)) {
                            Source::Text(text) => Some(words_of(&text)),
                            _ => None,
                        })
                        .collect()
                })
                .iter()
                .any(|file| file.all.contains(module))
        })
    }
}

fn words_of(text: &str) -> FileWords {
    let mut found = FileWords {
        all: BTreeSet::new(),
        star: BTreeSet::new(),
    };
    for line in text.lines() {
        let code = line.split('#').next().unwrap_or(line);
        let words = || {
            code.split(|ch: char| !ch.is_alphanumeric() && ch != '_')
                .filter(|word| !word.is_empty())
                .map(str::to_string)
        };
        if code.contains("import *") {
            found.star.extend(words());
        }
        found.all.extend(words());
    }
    found
}

/// The classes of a module that unittest certainly does not collect: every
/// base, through every class it leads to, is `object` or a class of the
/// module, and none is a unittest case.
#[derive(Default)]
struct PlainClasses {
    by_file: BTreeMap<PathBuf, BTreeSet<String>>,
}

impl PlainClasses {
    fn holds(
        &mut self,
        sources: &HashMap<PathBuf, String>,
        file: &Path,
        test: &PythonTest,
    ) -> bool {
        let Some((class, _)) = test.qualified_name.split_once('.') else {
            return false;
        };
        if test.framework == PythonFramework::Unittest {
            return false;
        }
        self.by_file
            .entry(file.to_path_buf())
            .or_insert_with(|| {
                let parsed = sources
                    .get(file)
                    .and_then(|text| parse_module_result(file, text).ok());
                match parsed {
                    Some(Mod::Module(module)) => {
                        super::owners_tests::plain_class_names(&module.body)
                    }
                    _ => BTreeSet::new(),
                }
            })
            .contains(class)
    }
}

fn relative_to(file: &Path, dir: &Path) -> String {
    let relative = file.strip_prefix(dir).unwrap_or(file);
    relative
        .components()
        .map(|component| component.as_os_str().to_string_lossy().into_owned())
        .collect::<Vec<_>>()
        .join("/")
}

/// Each cumulative path of `relative`: `a/b/c.py` gives `a`, `a/b`, `a/b/c.py`.
fn prefixes(relative: &str) -> Vec<&str> {
    let mut found: Vec<&str> = relative
        .match_indices('/')
        .map(|(index, _)| &relative[..index])
        .collect();
    found.push(relative);
    found
}

enum Source {
    Missing,
    Text(String),
    Unreadable,
}

fn read_source(root: &Path, relative: &Path) -> Source {
    let full = root.join(relative);
    match std::fs::metadata(&full) {
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Source::Missing,
        Err(_) => Source::Unreadable,
        Ok(meta) if !meta.is_file() => Source::Missing,
        Ok(meta) if meta.len() > MAX_CONFIG_BYTES => Source::Unreadable,
        Ok(_) => std::fs::read_to_string(&full).map_or(Source::Unreadable, Source::Text),
    }
}

/// The collection rules one directory contributes.
#[derive(Default)]
struct DirRules {
    conftest: Option<ConftestRules>,
    configs: Vec<IniRules>,
}

impl DirRules {
    fn read(root: &Path, dir: &Path) -> Self {
        let conftest = match read_source(root, &dir.join("conftest.py")) {
            Source::Missing => None,
            Source::Unreadable => Some(ConftestRules::unevaluated()),
            Source::Text(text) => Some(ConftestRules::parse(&text)),
        };
        Self {
            conftest,
            configs: read_directory_configs(root, dir),
        }
    }

    fn is_empty(&self) -> bool {
        self.configs.is_empty() && self.conftest.as_ref().is_none_or(ConftestRules::is_inert)
    }

    fn may_run_xfail(&self) -> bool {
        self.configs.iter().any(IniRules::may_run_xfail)
    }

    fn file_exclusion(&self, relative: &str) -> Option<&'static str> {
        self.conftest
            .as_ref()
            .and_then(|rules| rules.exclusion(relative))
            .or_else(|| {
                self.configs
                    .iter()
                    .find_map(|rules| rules.file_exclusion(relative))
            })
    }

    fn test_exclusion(&self, test: &PythonTest) -> Option<&'static str> {
        self.configs
            .iter()
            .find_map(|rules| rules.test_exclusion(test))
    }

    /// Whether this directory has an `addopts` expression or a hook that
    /// selects among collected tests.
    fn selects_tests(&self) -> bool {
        self.conftest
            .as_ref()
            .is_some_and(|conftest| conftest.modify_items.is_some())
            || self.configs.iter().any(|rules| {
                rules.marker_expression.is_some() || rules.keyword_expression.is_some()
            })
    }

    /// The reason `addopts -m` / `-k` or the conftest hook withholds `test`.
    /// The expressions select pytest and unittest tests alike.
    fn selection_exclusion(
        &self,
        test: &PythonTest,
        relative: &str,
        marks: &FileMarks,
        facts: &ChainFacts<'_>,
    ) -> Option<&'static str> {
        if let Some(hook) = self.conftest.as_ref().and_then(|c| c.modify_items.as_ref())
            && hook.affects(test, relative, marks)
        {
            return Some(selection::MODIFY_ITEMS);
        }
        self.configs.iter().find_map(|rules| {
            let marker = rules.marker_expression.as_ref().map(|expression| {
                (
                    selection::marker_verdict(expression, test, marks, facts),
                    selection::MARKER_EXPRESSION,
                )
            });
            let keyword = rules.keyword_expression.as_ref().map(|expression| {
                (
                    selection::keyword_verdict(expression, test, relative, marks, facts),
                    selection::KEYWORD_EXPRESSION,
                )
            });
            let verdicts = [marker, keyword];
            let deselected = verdicts
                .iter()
                .flatten()
                .find_map(|(verdict, reason)| (*verdict == Verdict::Deselected).then_some(*reason));
            deselected.or_else(|| {
                verdicts
                    .iter()
                    .flatten()
                    .any(|(verdict, _)| *verdict == Verdict::Unknown)
                    .then_some(UNEVALUATED_CONFIG)
            })
        })
    }
}

/// `collect_ignore` / `collect_ignore_glob` of one `conftest.py`.
#[derive(Default)]
struct ConftestRules {
    ignore: Vec<String>,
    ignore_glob: Vec<String>,
    unevaluated: bool,
    /// A `pytest_collection_modifyitems` hook that can deselect or skip.
    modify_items: Option<ModifyItems>,
    /// Mark names the conftest spells while calling `add_marker`.
    added_marks: Vec<String>,
}

/// Names whose presence in a statement this pass does not evaluate marks the
/// conftest unevaluated.
const COLLECTION_NAMES: &[&str] = &[
    "collect_ignore",
    "pytest_ignore_collect",
    "pytest_collect_file",
    "pytest_pycollect_makeitem",
];

impl ConftestRules {
    fn unevaluated() -> Self {
        Self {
            unevaluated: true,
            ..Self::default()
        }
    }

    fn is_inert(&self) -> bool {
        !self.unevaluated
            && self.ignore.is_empty()
            && self.ignore_glob.is_empty()
            && self.modify_items.is_none()
            && self.added_marks.is_empty()
    }

    fn parse(source: &str) -> Self {
        let mut rules = Self {
            modify_items: ModifyItems::parse(source),
            added_marks: selection::conftest_added_marks(source),
            ..Self::default()
        };
        if !COLLECTION_NAMES.iter().any(|name| source.contains(name)) {
            return rules;
        }
        // Through the shared nesting budget, so a deeply nested conftest
        // refuses instead of reaching the recursive parser.
        let Ok(Mod::Module(module)) =
            super::source_facts::parse_module_result(Path::new("conftest.py"), source)
        else {
            rules.unevaluated = true;
            return rules;
        };
        for stmt in &module.body {
            rules.visit(stmt, source, false);
        }
        rules
    }

    /// Evaluate one statement. A version- or environment-guarded `if` is
    /// evaluated as the union of both branches (every branch is treated as
    /// taken, and an assignment inside a branch only adds), so the files it
    /// could ignore are withheld and nothing else is. A statement that names
    /// a collection switch in a form not understood marks the conftest
    /// unevaluated.
    fn visit(&mut self, stmt: &Stmt, source: &str, branch: bool) {
        if let Stmt::If(node) = stmt {
            if mentions_collection_name(source, node.test.range()) {
                self.unevaluated = true;
            }
            for inner in node.body.iter().chain(&node.orelse) {
                self.visit(inner, source, true);
            }
            return;
        }
        if self.evaluate(stmt, branch) {
            return;
        }
        if mentions_collection_name(source, range_with_decorators(stmt)) {
            self.unevaluated = true;
        }
    }

    /// Evaluate a plain top-level `collect_ignore` statement. False when the
    /// statement is not one of the understood forms.
    fn evaluate(&mut self, stmt: &Stmt, branch: bool) -> bool {
        match stmt {
            Stmt::Assign(assign) if assign.targets.len() == 1 => {
                let (Some(list), Some(name)) =
                    (string_list(&assign.value), switch_name(&assign.targets[0]))
                else {
                    return false;
                };
                if branch {
                    self.slot(name).extend(list);
                } else {
                    *self.slot(name) = list;
                }
                true
            }
            Stmt::AugAssign(assign) if matches!(assign.op, ast::Operator::Add) => {
                let (Some(list), Some(name)) =
                    (string_list(&assign.value), switch_name(&assign.target))
                else {
                    return false;
                };
                self.slot(name).extend(list);
                true
            }
            Stmt::Expr(expr) => {
                let Expr::Call(call) = expr.value.as_ref() else {
                    return false;
                };
                let Expr::Attribute(attribute) = call.func.as_ref() else {
                    return false;
                };
                let (Some(name), true) = (
                    switch_name(&attribute.value),
                    call.keywords.is_empty() && call.args.len() == 1,
                ) else {
                    return false;
                };
                let added = match attribute.attr.as_str() {
                    "append" => string_literal(&call.args[0]).map(|value| vec![value]),
                    "extend" => string_list(&call.args[0]),
                    _ => None,
                };
                let Some(added) = added else {
                    return false;
                };
                self.slot(name).extend(added);
                true
            }
            _ => false,
        }
    }

    fn slot(&mut self, name: &str) -> &mut Vec<String> {
        if name == "collect_ignore" {
            &mut self.ignore
        } else {
            &mut self.ignore_glob
        }
    }

    fn exclusion(&self, relative: &str) -> Option<&'static str> {
        if self.unevaluated {
            return Some(UNEVALUATED_CONFTEST);
        }
        let mut excluded = false;
        for entry in &self.ignore {
            let Some(entry) = normalize_entry(entry) else {
                return Some(UNEVALUATED_CONFTEST);
            };
            excluded |= prefixes(relative).contains(&entry.as_str());
        }
        for glob in &self.ignore_glob {
            if glob.contains('[') || normalize_entry(glob).is_none() {
                return Some(UNEVALUATED_CONFTEST);
            }
            let glob = glob.trim_start_matches("./");
            excluded |= prefixes(relative)
                .into_iter()
                .any(|prefix| segment_glob_matches(glob, prefix));
        }
        excluded.then_some(COLLECT_IGNORE)
    }
}

/// A statement's range, widened to its decorators: a `def` or `class` range
/// starts at the keyword, so `@pytest.hookimpl(specname="pytest_ignore_collect")`
/// would otherwise fall outside the collection-name scan.
fn range_with_decorators(stmt: &Stmt) -> rustpython_parser::text_size::TextRange {
    let range = stmt.range();
    let decorators = match stmt {
        Stmt::FunctionDef(node) => &node.decorator_list,
        Stmt::AsyncFunctionDef(node) => &node.decorator_list,
        Stmt::ClassDef(node) => &node.decorator_list,
        _ => return range,
    };
    let start = decorators
        .iter()
        .map(|decorator| decorator.range().start())
        .chain(std::iter::once(range.start()))
        .min()
        .unwrap_or_else(|| range.start());
    rustpython_parser::text_size::TextRange::new(start, range.end())
}

fn mentions_collection_name(source: &str, range: rustpython_parser::text_size::TextRange) -> bool {
    let text = source
        .get(usize::from(range.start())..usize::from(range.end()))
        .unwrap_or(source);
    COLLECTION_NAMES.iter().any(|name| text.contains(name))
}

fn switch_name(expr: &Expr) -> Option<&str> {
    match expr {
        Expr::Name(name)
            if matches!(name.id.as_str(), "collect_ignore" | "collect_ignore_glob") =>
        {
            Some(name.id.as_str())
        }
        _ => None,
    }
}

fn string_literal(expr: &Expr) -> Option<String> {
    match expr {
        Expr::Constant(constant) => match &constant.value {
            ast::Constant::Str(value) => Some(value.clone()),
            _ => None,
        },
        _ => None,
    }
}

fn string_list(expr: &Expr) -> Option<Vec<String>> {
    let elements = match expr {
        Expr::List(list) => &list.elts,
        Expr::Tuple(tuple) => &tuple.elts,
        _ => return None,
    };
    elements.iter().map(string_literal).collect()
}

/// A workspace-relative path entry with `.` segments and a trailing `/`
/// removed. None for an absolute path, a `..` segment, a backslash or an
/// empty entry, none of which this pass resolves.
fn normalize_entry(entry: &str) -> Option<String> {
    if entry.starts_with('/') || entry.contains('\\') {
        return None;
    }
    let segments: Vec<&str> = entry
        .split('/')
        .filter(|segment| !segment.is_empty() && *segment != ".")
        .collect();
    if segments.is_empty() || segments.contains(&"..") {
        return None;
    }
    Some(segments.join("/"))
}

#[derive(Clone, Copy)]
enum ConfigFormat {
    Ini(&'static str),
    Toml(&'static [&'static [&'static str]]),
}

/// Outcome of asking whether one present file is pytest's inifile.
enum ConfigCandidate {
    /// Present but not a pytest config (no required section or table).
    Absent,
    /// Unparsable: which file pytest would pick is not established.
    Unsure,
    /// This file is the inifile; `Vec` is empty when it matches by presence
    /// with no pytest section (for example an empty `pytest.ini`).
    Selected(Vec<IniRules>),
}

/// Files pytest may use as the inifile, in pytest's precedence order.
/// The first match in a directory wins; an unreadable or unparsable
/// candidate, or `addopts` that rewrite the config file, falls back to
/// unioning every present file so this pass only over-withholds.
const CONFIG_FILES: [(&str, ConfigFormat); 7] = [
    ("pytest.toml", ConfigFormat::Toml(&[&["pytest"]])),
    (".pytest.toml", ConfigFormat::Toml(&[&["pytest"]])),
    ("pytest.ini", ConfigFormat::Ini("pytest")),
    (".pytest.ini", ConfigFormat::Ini("pytest")),
    (
        "pyproject.toml",
        ConfigFormat::Toml(&[&["tool", "pytest", "ini_options"], &["tool", "pytest"]]),
    ),
    ("tox.ini", ConfigFormat::Ini("pytest")),
    ("setup.cfg", ConfigFormat::Ini("tool:pytest")),
];

/// The inifile names this pass reads, in precedence order. The editor
/// server's watcher list (`config::PYTEST_CONFIG_FILE_NAMES`) must name the
/// same files; a test binds the two.
#[cfg(test)]
pub(super) fn config_file_names() -> Vec<&'static str> {
    CONFIG_FILES.iter().map(|(name, _)| *name).collect()
}

/// `pytest.toml` / `.pytest.toml` / `pytest.ini` / `.pytest.ini` match by
/// presence, including when empty.
fn inifile_matches_by_presence(name: &str) -> bool {
    matches!(
        name,
        "pytest.toml" | ".pytest.toml" | "pytest.ini" | ".pytest.ini"
    )
}

fn read_directory_configs(root: &Path, dir: &Path) -> Vec<IniRules> {
    match select_directory_inifile(root, dir) {
        Some(configs) => configs,
        None => union_directory_configs(root, dir),
    }
}

/// The inifile pytest would pick in `dir`, or `None` when that choice is not
/// established and the caller should union every present file.
fn select_directory_inifile(root: &Path, dir: &Path) -> Option<Vec<IniRules>> {
    for (name, format) in CONFIG_FILES {
        match read_source(root, &dir.join(name)) {
            Source::Missing => {}
            Source::Unreadable => return None,
            Source::Text(text) => match format.consider(name, &text) {
                ConfigCandidate::Absent => {}
                ConfigCandidate::Unsure => return None,
                ConfigCandidate::Selected(rules) => {
                    if rules.iter().any(IniRules::rewrites_config_file) {
                        return None;
                    }
                    return Some(rules);
                }
            },
        }
    }
    Some(Vec::new())
}

fn union_directory_configs(root: &Path, dir: &Path) -> Vec<IniRules> {
    let mut configs = Vec::new();
    for (name, format) in CONFIG_FILES {
        match read_source(root, &dir.join(name)) {
            Source::Missing => {}
            Source::Unreadable => configs.push(IniRules::unevaluated()),
            Source::Text(text) => configs.extend(format.rules(&text)),
        }
    }
    configs
}

impl ConfigFormat {
    fn consider(self, name: &str, text: &str) -> ConfigCandidate {
        match self {
            Self::Ini(section) => match ini_section(text, section) {
                Err(()) => ConfigCandidate::Unsure,
                Ok(None) if inifile_matches_by_presence(name) => {
                    ConfigCandidate::Selected(Vec::new())
                }
                Ok(None) => ConfigCandidate::Absent,
                Ok(Some(options)) => ConfigCandidate::Selected(vec![IniRules::from_options(
                    options
                        .into_iter()
                        .map(|(key, value)| (key, split_args(&value)))
                        .collect(),
                )]),
            },
            Self::Toml(tables) => {
                let Ok(document) = toml::from_str::<toml::Table>(text) else {
                    return ConfigCandidate::Unsure;
                };
                let rules: Vec<IniRules> = tables
                    .iter()
                    .filter_map(|path| toml_table(&document, path))
                    .map(|table| {
                        IniRules::from_options(
                            table
                                .iter()
                                .map(|(key, value)| (key.clone(), toml_words(value)))
                                .collect(),
                        )
                    })
                    .collect();
                if rules.is_empty() && !inifile_matches_by_presence(name) {
                    ConfigCandidate::Absent
                } else {
                    ConfigCandidate::Selected(rules)
                }
            }
        }
    }

    fn rules(self, text: &str) -> Vec<IniRules> {
        match self {
            Self::Ini(section) => match ini_section(text, section) {
                Err(()) => vec![IniRules::unevaluated()],
                Ok(None) => Vec::new(),
                Ok(Some(options)) => vec![IniRules::from_options(
                    options
                        .into_iter()
                        .map(|(key, value)| (key, split_args(&value)))
                        .collect(),
                )],
            },
            Self::Toml(tables) => {
                let Ok(document) = toml::from_str::<toml::Table>(text) else {
                    return vec![IniRules::unevaluated()];
                };
                tables
                    .iter()
                    .filter_map(|path| toml_table(&document, path))
                    .map(|table| {
                        IniRules::from_options(
                            table
                                .iter()
                                .map(|(key, value)| (key.clone(), toml_words(value)))
                                .collect(),
                        )
                    })
                    .collect()
            }
        }
    }
}

fn toml_table<'a>(document: &'a toml::Table, path: &[&str]) -> Option<&'a toml::Table> {
    let mut table = document;
    for key in path {
        table = table.get(*key)?.as_table()?;
    }
    Some(table)
}

fn toml_words(value: &toml::Value) -> Option<Vec<String>> {
    match value {
        toml::Value::String(text) => split_args(text),
        toml::Value::Array(items) => items
            .iter()
            .map(|item| item.as_str().map(str::to_string))
            .collect(),
        _ => None,
    }
}

/// The `key = value` pairs of one ini section: Ok(None) when the section is
/// absent, Err when the file is not a shape this reader understands.
fn ini_section(text: &str, section: &str) -> Result<Option<BTreeMap<String, String>>, ()> {
    let mut found: Option<BTreeMap<String, String>> = None;
    let mut inside = false;
    let mut last_key: Option<String> = None;
    for line in text.lines() {
        let trimmed = line.trim();
        if trimmed.is_empty() || trimmed.starts_with('#') || trimmed.starts_with(';') {
            continue;
        }
        let continuation = line.starts_with([' ', '\t']);
        if continuation && let Some(key) = &last_key {
            if let Some(options) = found.as_mut().filter(|_| inside)
                && let Some(value) = options.get_mut(key)
            {
                value.push('\n');
                value.push_str(trimmed);
            }
            continue;
        }
        if let Some(name) = trimmed.strip_prefix('[') {
            let Some(name) = name.strip_suffix(']') else {
                return Err(());
            };
            inside = name == section;
            last_key = None;
            if inside {
                if found.is_some() {
                    return Err(());
                }
                found = Some(BTreeMap::new());
            }
            continue;
        }
        if !inside {
            last_key = None;
            continue;
        }
        let Some(split) = trimmed.find(['=', ':']) else {
            return Err(());
        };
        let key = trimmed[..split].trim().to_string();
        let value = trimmed[split + 1..].trim().to_string();
        let Some(options) = found.as_mut() else {
            return Err(());
        };
        if key.is_empty() || options.insert(key.clone(), value).is_some() {
            return Err(());
        }
        last_key = Some(key);
    }
    Ok(found)
}

/// `shlex.split` for the quoting forms that need no escape handling. None for
/// a backslash or an unterminated quote.
fn split_args(value: &str) -> Option<Vec<String>> {
    let mut words = Vec::new();
    let mut current = String::new();
    let mut started = false;
    let mut quote: Option<char> = None;
    for ch in value.chars() {
        match quote {
            Some(open) if ch == open => quote = None,
            Some(_) => current.push(ch),
            None if ch == '\\' => return None,
            None if ch == '\'' || ch == '"' => {
                quote = Some(ch);
                started = true;
            }
            None if ch.is_whitespace() => {
                if started {
                    words.push(std::mem::take(&mut current));
                    started = false;
                }
            }
            None => {
                current.push(ch);
                started = true;
            }
        }
    }
    if quote.is_some() {
        return None;
    }
    if started {
        words.push(current);
    }
    Some(words)
}

/// The pytest options of one configuration section that decide collection.
#[derive(Default)]
struct IniRules {
    python_files: Option<Vec<String>>,
    python_classes: Option<Vec<String>>,
    python_functions: Option<Vec<String>>,
    testpaths: Option<Vec<String>>,
    norecursedirs: Option<Vec<String>>,
    ignore: Vec<String>,
    ignore_glob: Vec<String>,
    /// The last `-m` expression of `addopts` (pytest keeps the last one).
    marker_expression: Option<Expression>,
    /// The last `-k` expression of `addopts`.
    keyword_expression: Option<Expression>,
    unevaluated: bool,
    /// `addopts` contains `-c` / `--rootdir` / `--config-file`, so pytest may
    /// not be using this file as the inifile.
    config_file_override: bool,
    /// `addopts` contains `--runxfail`: an `xfail` mark is ignored and the
    /// test reports like any other (#17845 review).
    runxfail: bool,
}

impl IniRules {
    fn unevaluated() -> Self {
        Self {
            unevaluated: true,
            ..Self::default()
        }
    }

    fn rewrites_config_file(&self) -> bool {
        self.config_file_override
    }

    /// Whether pytest may run with `--runxfail` under this section: it says
    /// so, or the section is not read whole (`addopts` unread, `-o`).
    fn may_run_xfail(&self) -> bool {
        self.runxfail || self.unevaluated
    }

    fn from_options(options: BTreeMap<String, Option<Vec<String>>>) -> Self {
        let mut rules = Self::default();
        for (key, words) in options {
            let slot = match key.as_str() {
                "python_files" => &mut rules.python_files,
                "python_classes" => &mut rules.python_classes,
                "python_functions" => &mut rules.python_functions,
                "testpaths" => &mut rules.testpaths,
                "norecursedirs" => &mut rules.norecursedirs,
                "addopts" => {
                    match words {
                        Some(words) => rules.scan_addopts(&words),
                        None => rules.unevaluated = true,
                    }
                    continue;
                }
                _ => continue,
            };
            // An option that is present but empty, quoted oddly, or built from
            // path separators or character classes this pass does not match
            // is not evaluated.
            // Conservative reading, not pytest semantics: read a single
            // trailing slash (`env/`) as the basename pattern `env`, which may
            // withhold more than pytest does but never grants credit. A plain
            // interior-slash path (`tests/mypy_test_cases`) is evaluated by
            // `norecursedir_path_matches`; any other `/` (`a/b/`, `/`, `env//`,
            // or a slash entry holding a glob) stays unevaluated.
            let words = if key == "norecursedirs" {
                words.map(|words| {
                    words
                        .into_iter()
                        .map(|word| match word.strip_suffix('/') {
                            Some(name) if name.contains('/') => format!("{name}//"),
                            Some(name) => name.to_string(),
                            None => word,
                        })
                        .collect::<Vec<_>>()
                })
            } else {
                words
            };
            let usable = words.filter(|words| {
                !words.is_empty()
                    && words.iter().all(|word| {
                        !word.is_empty()
                            && !word.contains('[')
                            && (key == "testpaths"
                                || !word.contains('/')
                                || (key == "norecursedirs" && plain_relative_path(word)))
                    })
            });
            match usable {
                Some(words) => *slot = Some(words),
                None => rules.unevaluated = true,
            }
        }
        rules
    }

    fn scan_addopts(&mut self, words: &[String]) {
        let mut index = 0;
        while index < words.len() {
            let word = &words[index];
            index += 1;
            if let Some(long) = word.strip_prefix("--") {
                let (name, inline) = match long.split_once('=') {
                    Some((name, value)) => (format!("--{name}"), Some(value.to_string())),
                    None => (word.clone(), None),
                };
                if name == "--runxfail" {
                    self.runxfail = true;
                }
                if let Some(kind) = ignore_kind(&name) {
                    let separate = inline.is_none();
                    let value = inline.or_else(|| {
                        let value = words.get(index).cloned();
                        index += usize::from(value.is_some());
                        value
                    });
                    match value {
                        // pytest rejects `--ignore -q` (an option where the
                        // value belongs) before collecting anything.
                        Some(value) if separate && value.starts_with('-') => {
                            self.unevaluated = true;
                        }
                        Some(value) if kind == IgnoreKind::Path => self.ignore.push(value),
                        Some(value) => self.ignore_glob.push(value),
                        None => self.unevaluated = true,
                    }
                } else if inline.is_none() && VALUE_OPTIONS.contains(&name.as_str()) {
                    // The next token is this option's value (a report or log
                    // path), not a positional collection argument.
                    index += usize::from(index < words.len());
                } else if ["--ov", "--ro", "--confc", "--config"]
                    .iter()
                    .any(|prefix| name.starts_with(prefix))
                {
                    // `--override-ini`, `--rootdir`, `--confcutdir`,
                    // `--config-file` change which rules apply.
                    self.unevaluated = true;
                    // `-c` / `--rootdir` / `--config-file` pick a different
                    // inifile; `--override-ini` and `--confcutdir` do not.
                    self.config_file_override |= ["--ro", "--config"]
                        .iter()
                        .any(|prefix| name.starts_with(prefix));
                }
            } else if let Some((kind, attached)) = selection_option(word) {
                let text = match attached {
                    Some(text) => Some(text.to_string()),
                    None => {
                        let value = words.get(index).cloned();
                        index += usize::from(value.is_some());
                        value
                    }
                };
                match text {
                    None => self.unevaluated = true,
                    // An empty expression selects everything, as in pytest.
                    Some(text) if text.trim().is_empty() => *self.selection_slot(kind) = None,
                    Some(text) => match Expression::parse(&text) {
                        Some(expression) => *self.selection_slot(kind) = Some(expression),
                        None => self.unevaluated = true,
                    },
                }
            } else if word.starts_with('-') {
                // `-o name=value` and `-c file` rewrite configuration.
                if word.starts_with("-o") || word.starts_with("-c") {
                    self.unevaluated = true;
                    self.config_file_override |= word.starts_with("-c");
                }
            } else if word.contains('/') || word.ends_with(".py") || word.contains(".py::") {
                // A positional path restricts collection like a command-line
                // argument.
                self.unevaluated = true;
            }
        }
    }

    fn selection_slot(&mut self, kind: char) -> &mut Option<Expression> {
        if kind == 'm' {
            &mut self.marker_expression
        } else {
            &mut self.keyword_expression
        }
    }

    fn file_exclusion(&self, relative: &str) -> Option<&'static str> {
        if self.unevaluated {
            return Some(UNEVALUATED_CONFIG);
        }
        let all = prefixes(relative);
        for entry in &self.ignore {
            let Some(entry) = normalize_entry(entry) else {
                return Some(UNEVALUATED_CONFIG);
            };
            if all.contains(&entry.as_str()) {
                return Some(IGNORE);
            }
        }
        for glob in &self.ignore_glob {
            if glob.contains('[') || glob.contains('\\') {
                return Some(UNEVALUATED_CONFIG);
            }
            // pytest matches the pattern against the absolute path; the
            // relative spelling and an any-prefix spelling both count.
            let glob = glob.trim_start_matches("./");
            if all.iter().any(|prefix| {
                segment_glob_matches(glob, prefix)
                    || segment_glob_matches(glob, &format!("/{prefix}"))
            }) {
                return Some(IGNORE);
            }
        }
        if let Some(patterns) = &self.norecursedirs {
            let directories = &all[..all.len() - 1];
            if directories.iter().any(|directory| {
                let name = directory.rsplit('/').next().unwrap_or(directory);
                patterns.iter().any(|pattern| {
                    if pattern.contains('/') {
                        norecursedir_path_matches(pattern, directory)
                    } else {
                        segment_glob_matches(pattern, name)
                    }
                })
            }) {
                return Some(NORECURSEDIRS);
            }
        }
        if let Some(patterns) = &self.python_files {
            let name = relative.rsplit('/').next().unwrap_or(relative);
            if !patterns
                .iter()
                .any(|pattern| segment_glob_matches(pattern, name))
            {
                return Some(PYTHON_FILES);
            }
        }
        if let Some(entries) = &self.testpaths {
            let mut selected = false;
            for entry in entries {
                if matches!(entry.as_str(), "." | "./") {
                    selected = true;
                    continue;
                }
                let Some(entry) = normalize_entry(entry) else {
                    return Some(UNEVALUATED_CONFIG);
                };
                selected |= all.iter().any(|prefix| path_glob_matches(&entry, prefix));
            }
            if !selected {
                return Some(TESTPATHS);
            }
        }
        None
    }

    fn test_exclusion(&self, test: &PythonTest) -> Option<&'static str> {
        if test.framework != PythonFramework::Pytest {
            return None;
        }
        let mut segments: Vec<&str> = test.qualified_name.split('.').collect();
        let function = segments.pop()?;
        if let Some(prefixes) = &self.python_classes
            && !segments.iter().all(|class| name_selected(class, prefixes))
        {
            return Some(PYTHON_CLASSES);
        }
        if let Some(prefixes) = &self.python_functions
            && !name_selected(function, prefixes)
        {
            return Some(PYTHON_FUNCTIONS);
        }
        None
    }
}

/// A short option that selects by marker (`-m`) or keyword (`-k`): its
/// letter, and the expression when it is attached (`-mslow`). The letter may
/// follow value-less short flags (`-qm`).
fn selection_option(word: &str) -> Option<(char, Option<&str>)> {
    let letters = word
        .strip_prefix('-')
        .filter(|rest| !rest.starts_with('-'))?;
    let at = letters.find(|ch| !"qvxsl".contains(ch))?;
    let kind = letters[at..]
        .chars()
        .next()
        .filter(|ch| *ch == 'm' || *ch == 'k')?;
    let attached = &letters[at + 1..];
    Some((kind, (!attached.is_empty()).then_some(attached)))
}

/// A `norecursedirs` entry with an interior `/` that holds no glob
/// metacharacter, no empty or dot segment and is not absolute.
fn plain_relative_path(word: &str) -> bool {
    !word.contains(['*', '?', '[', '\\'])
        && word
            .split('/')
            .all(|segment| !segment.is_empty() && segment != "." && segment != "..")
}

/// pytest's `fnmatch_ex` turns a separator-bearing pattern `p` into `*/p`
/// and matches it against the absolute directory path, so a plain path
/// matches any directory whose path ends in `/p`. `directory` is relative to
/// the config directory, so the ancestors that may supply the front of `p`
/// are unseen: also treat a directory that is a tail of `p` as excluded.
/// That only withholds credit, never grants it.
fn norecursedir_path_matches(pattern: &str, directory: &str) -> bool {
    directory == pattern
        || directory.ends_with(&format!("/{pattern}"))
        || pattern.ends_with(&format!("/{directory}"))
}

/// pytest's `python_classes` / `python_functions` rule: a prefix, or a glob
/// when the option holds `*` or `?`.
fn name_selected(name: &str, options: &[String]) -> bool {
    options.iter().any(|option| {
        name.starts_with(option.as_str())
            || (option.contains(['*', '?']) && segment_glob_matches(option, name))
    })
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum IgnoreKind {
    Path,
    Glob,
}

/// Common options that take a space-separated value which may look like a
/// path; the value is never a positional collection argument.
const VALUE_OPTIONS: &[&str] = &[
    "--junitxml",
    "--junit-xml",
    "--html",
    "--log-file",
    "--basetemp",
    "--report-log",
    "--resultlog",
    "--cov-report",
    "--cov-config",
    "--alluredir",
    "--cache-dir",
    "--json-report-file",
];

/// `--ignore` and `--ignore-glob`, including argparse's unambiguous prefixes.
fn ignore_kind(name: &str) -> Option<IgnoreKind> {
    if name == "--ignore" || (name.len() >= 4 && "--ignore".starts_with(name)) {
        Some(IgnoreKind::Path)
    } else if name == "--ignore-glob" || (name.len() > 8 && "--ignore-glob".starts_with(name)) {
        Some(IgnoreKind::Glob)
    } else {
        None
    }
}

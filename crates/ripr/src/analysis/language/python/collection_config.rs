//! Collection rules pytest reads from outside the test file.
//!
//! A test pytest never collects does not run, so its assertion is no evidence
//! about the changed behavior. Project-level collection rules
//! are evaluated here so a skipped-at-collection test gets the
//! `test_activation_unestablished` limit. Unlike an unconditional
//! `@pytest.mark.skip`, which provably never runs and so leaves a gap, a
//! command line naming the file can bypass these rules, so they stay
//! unestablished:
//!
//! - `conftest.py` `collect_ignore` / `collect_ignore_glob`, relative to the
//!   conftest's directory;
//! - a source-discovered conftest's supported session-wide item filter, for the
//!   tests under the same pytest configuration folder;
//! - the pytest configuration of a directory (`pytest.ini`, `.pytest.ini`,
//!   `tox.ini` `[pytest]`, `setup.cfg` `[tool:pytest]`, `pyproject.toml`
//!   `[tool.pytest.ini_options]` / `[tool.pytest]`, `pytest.toml`): the
//!   options `python_files`, `python_classes`, `python_functions`,
//!   `testpaths`, `norecursedirs` and `--ignore` / `--ignore-glob` in
//!   `addopts`.
//!
//! The reading is parse-everything-or-refuse. A form this module cannot
//! evaluate (an unterminated quote, a character class, a computed
//! `collect_ignore`, a collection hook other than a plain
//! `def pytest_collect_file`, which only adds collectors and is inert here
//! (#20293), an unreadable or unparsable file,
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
//! every present file so this pass only over-withholds. Path-relative options
//! (`testpaths`, `norecursedirs`, `python_files`, and `addopts` ignores) are
//! read from the nearest pytest inifile at or above the test file, relative to
//! that directory. Conftest rules on the directory chain stay conservative
//! because a static read cannot know the invocation `rootdir`.
//!
//! With no `python_files` option, a module must have a name a runner selects by
//! default, or be named by another file that can run it (`NamedModules::loads`,
//! #20122).
//!
//! `addopts` `-m` / `-k` expressions and a chain conftest's
//! `pytest_collection_modifyitems` hook are read by [`selection`] (#17966): a
//! test they deselect, or one whose selection cannot be settled, is withheld.
//! A hook `collection_item_filter` reads in full withholds only the tests it
//! removes.
//!
//! Not modelled (credit is unchanged): the default `norecursedirs`,
//! `--deselect` selection, positional arguments given on the command line,
//! and plugins. Those are named limits of this pass, not claims that the
//! tests run.

mod selection;

use super::collection_item_filter::{self, ItemFilter};
use super::collection_item_keywords::{Carriers, may_add_keyword, project_module};
use super::source_facts::parse_module_result;
use super::test_activation::{DeclarationSite, collection_control, collection_control_with_detail};
use super::{PythonFramework, PythonTest};
use crate::analysis::committed_source::{committed_text_at, is_file_at};
use crate::analysis::language::python::rustpython_substrate::{Mode, Tok, lexer::lex};
use crate::analysis::path_glob::{path_glob_matches, segment_glob_matches};
use rustpython_parser::ast::{self, Expr, Mod, Ranged, Stmt};
use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::path::{Path, PathBuf};

mod runxfail_option;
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
    // pytest_collection_modifyitems receives the session list once all conftests
    // are registered. A nested conftest can filter a sibling directory's file.
    let conftest_dirs: Vec<&Path> = sources
        .keys()
        .filter(|file| file.file_name().is_some_and(|name| name == "conftest.py"))
        .filter_map(|file| file.parent())
        .collect();
    let item_filters: Vec<(&Path, ItemFilter)> = conftest_dirs
        .iter()
        .filter_map(|dir| {
            let rules = dirs
                .entry(dir.to_path_buf())
                .or_insert_with(|| Arc::new(DirRules::read(root, dir)));
            Some((*dir, rules.conftest.as_ref()?.item_filter.clone()?))
        })
        .collect();
    let mut session = SessionFilters {
        root,
        conftest_dirs: &conftest_dirs,
        config_dirs: BTreeMap::new(),
        carriers: BTreeMap::new(),
        adders: BTreeMap::new(),
    };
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
        let nearest_config = nearest_config_on_chain(chain);
        if test.constant_rebinding.builtin_monkeypatch
            && chain
                .iter()
                .any(|(_, rules)| rules.configs.iter().any(|config| config.configures_plugins))
        {
            test.constant_rebinding.builtin_monkeypatch = false;
        }
        // `--runxfail` runs a condition-free `xfail` row as an ordinary case,
        // so the cases that leave it out may not be every input (#17845
        // review). The rows that run are still read: without them nothing
        // shows that no input reaches the edit (#21977).
        if let Some(cases) = &mut test.parametrize
            && cases.dropped_expected_failures
            && chain.iter().any(|(_, rules)| rules.may_run_xfail())
        {
            cases.may_have_more = true;
        }
        test.warning_may_fail = chain.iter().any(|(_, rules)| rules.warning_may_fail());
        // A function of the file that nothing calls may be a test under a
        // `python_functions` setting, so its body is read again (#22204).
        if test.constant_rebinding.leaves_unrun_functions_out()
            && chain.iter().any(|(_, rules)| {
                rules
                    .configs
                    .iter()
                    .any(IniRules::may_collect_other_functions)
            })
        {
            test.constant_rebinding.read_unrun_functions_again();
        }
        // An alternate INI reading may only withhold wildcard credit. Keep
        // warning_may_fail unchanged for identity swaps (#20843).
        if test.constant_rebinding.plain_wildcard_scope && may_block_wildcard(chain, test) {
            test.constant_rebinding.plain_wildcard_scope = false;
        }
        let file_reason = *file_reasons.entry(collected.clone()).or_insert_with(|| {
            chain.iter().find_map(|(dir, rules)| {
                let apply_ini = nearest_config.is_some_and(|(nearest, _)| nearest == dir);
                rules.file_exclusion(&relative_to(&collected, dir), apply_ini)
            })
        });
        let configured = file_reason
            .or_else(|| nearest_config.and_then(|(_, rules)| rules.test_exclusion(test)));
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
                            Source::Text(text) => FileMarks::parse(root, &collected, &text),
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
        let reason = reason.or_else(|| {
            item_filters
                .iter()
                .any(|(dir, filter)| session.may_remove(dir, filter, test, &mut dirs))
                .then_some(collection_item_filter::CONTROL)
        });
        if let Some(reason) = reason {
            let control = match nested_config_verify_detail(root, nearest_config, reason) {
                Some(detail) => {
                    collection_control_with_detail(reason, DeclarationSite::Module, detail)
                }
                None => collection_control(reason, DeclarationSite::Module),
            };
            if !test
                .activation_controls
                .iter()
                .any(|existing| existing == &control)
            {
                test.activation_controls.push(control);
            }
        }
    }
}

/// The nearest directory on `chain` (closest to the test file first) that
/// carries pytest configuration.
fn nearest_config_on_chain(
    chain: &[(PathBuf, Arc<DirRules>)],
) -> Option<&(PathBuf, Arc<DirRules>)> {
    chain.iter().find(|(_, rules)| rules.has_inifile)
}

/// When a collection control comes from a nested project's pytest config,
/// name that config directory so verification does not run at the workspace
/// root by mistake (#21908).
fn nested_config_verify_detail(
    root: &Path,
    nearest_config: Option<&(PathBuf, Arc<DirRules>)>,
    reason: &'static str,
) -> Option<String> {
    if reason == COLLECT_IGNORE
        || reason == UNEVALUATED_CONFTEST
        || reason == super::collection_item_filter::CONTROL
    {
        return None;
    }
    if !reason.starts_with("pytest.collection(") {
        return None;
    }
    let (config_dir, _) = nearest_config?;
    let config_rel = relative_to(config_dir, root);
    if config_rel.is_empty() {
        return None;
    }
    let config_file = selected_inifile_path(root, config_dir)?;
    Some(format!(
        "Run `python -m pytest --collect-only -q` from `{config_rel}` (see `{config_file}`). For ripr, use `ripr check --root {config_rel}`. If the test is missing, check the collection settings or add a test that pytest collects."
    ))
}

/// The workspace-relative path of the pytest inifile pytest would read in
/// `config_dir`, when exactly one candidate is selected.
fn selected_inifile_path(root: &Path, config_dir: &Path) -> Option<String> {
    let dir = relative_to(config_dir, root);
    match select_directory_inifile(root, config_dir) {
        ConfigCandidate::Selected(_) => {}
        ConfigCandidate::Absent | ConfigCandidate::Unsure => return None,
    }
    for (name, format) in CONFIG_FILES {
        let path = config_dir.join(name);
        let Source::Text(text) = read_source(root, &path) else {
            continue;
        };
        if matches!(format.consider(name, &text), ConfigCandidate::Absent) {
            continue;
        }
        return Some(if dir.is_empty() {
            name.to_string()
        } else {
            format!("{dir}/{name}")
        });
    }
    None
}

/// Which tests a conftest's session item filter can remove.
struct SessionFilters<'a> {
    root: &'a Path,
    conftest_dirs: &'a [&'a Path],
    /// Each folder's own pytest configuration folder.
    config_dirs: BTreeMap<PathBuf, Option<PathBuf>>,
    /// Per keyword and test file, the tests that may carry the keyword.
    carriers: BTreeMap<(String, PathBuf), Carriers>,
    /// Per keyword and configuration folder, whether a conftest may add it.
    adders: BTreeMap<(String, Option<PathBuf>), bool>,
}

impl SessionFilters<'_> {
    fn may_remove(
        &mut self,
        dir: &Path,
        filter: &ItemFilter,
        test: &PythonTest,
        dirs: &mut BTreeMap<PathBuf, Arc<DirRules>>,
    ) -> bool {
        let collected = test.collected_file();
        let folder = collected.parent().unwrap_or(Path::new(""));
        let config = self.config_dir(folder);
        // Two folders with their own configuration are two projects: a session
        // of one does not load the other's conftest.
        if config != self.config_dir(dir)
            || !self.loads_conftest(config.as_deref(), dir, folder, dirs)
        {
            return false;
        }
        match filter {
            ItemFilter::Filename(name) => collected
                .file_name()
                .is_some_and(|file| file == name.as_str()),
            ItemFilter::Keyword(keyword) => {
                self.conftests_may_add(keyword, config)
                    || self
                        .carriers_of(keyword, collected)
                        .contains(&test.qualified_name)
                    // An inherited test (#17852) also keeps the marks its
                    // body is written with.
                    || (test.collected_from.is_some()
                        && self
                            .carriers_of(keyword, &test.file)
                            .contains_member(&test.name))
            }
        }
    }

    fn carriers_of(&mut self, keyword: &str, file: &Path) -> &Carriers {
        self.carriers
            .entry((keyword.to_owned(), file.to_path_buf()))
            .or_insert_with(|| Carriers::read(self.root, file, keyword))
    }

    fn config_dir(&mut self, dir: &Path) -> Option<PathBuf> {
        if let Some(found) = self.config_dirs.get(dir) {
            return found.clone();
        }
        let found = dir
            .ancestors()
            .find(|dir| has_inifile(self.root, dir))
            .map(Path::to_path_buf);
        self.config_dirs.insert(dir.to_path_buf(), found.clone());
        found
    }

    /// Whether pytest loads the conftest of `dir` in the session that collects
    /// `folder`: it is above a collected folder, or collection enters it.
    fn loads_conftest(
        &self,
        config: Option<&Path>,
        dir: &Path,
        folder: &Path,
        dirs: &mut BTreeMap<PathBuf, Arc<DirRules>>,
    ) -> bool {
        if folder.starts_with(dir) {
            return true;
        }
        let base = config.unwrap_or(Path::new(""));
        let rules = dirs
            .entry(base.to_path_buf())
            .or_insert_with(|| Arc::new(DirRules::read(self.root, base)));
        let relative = relative_to(dir, base);
        rules.configs.is_empty() || rules.configs.iter().any(|rules| rules.may_enter(&relative))
    }

    fn conftests_may_add(&mut self, keyword: &str, config: Option<PathBuf>) -> bool {
        let key = (keyword.to_owned(), config);
        if let Some(found) = self.adders.get(&key) {
            return *found;
        }
        let conftest_dirs = self.conftest_dirs;
        let found = conftest_dirs.iter().any(|dir| {
            self.config_dir(dir) == key.1
                && match read_source(self.root, &dir.join("conftest.py")) {
                    Source::Missing => false,
                    Source::Unreadable => true,
                    Source::Text(text) => {
                        may_add_keyword(&text, keyword)
                            || self.plugins_may_add(&dir.join("conftest.py"), &text, keyword)
                    }
                }
        });
        self.adders.insert(key, found);
        found
    }

    /// Whether a project module that a conftest names in `pytest_plugins` can
    /// add the keyword, or the conftest cannot be read.
    fn plugins_may_add(&self, conftest: &Path, text: &str, keyword: &str) -> bool {
        if !text.contains("pytest_plugins") {
            return false;
        }
        let Some(modules) = string_values(text) else {
            return true;
        };
        modules.iter().any(|module| {
            project_module(self.root, conftest, module).is_some_and(|plugin| {
                match read_source(self.root, &plugin) {
                    Source::Text(text) => may_add_keyword(&text, keyword),
                    Source::Missing | Source::Unreadable => true,
                }
            })
        })
    }
}

/// The string literals of a module, or `None` at the first text the tokenizer
/// cannot read: at the end of an open bracket it returns the same error for
/// ever (#22134).
fn string_values(source: &str) -> Option<Vec<String>> {
    let mut values = Vec::new();
    for token in lex(source, Mode::Module) {
        if let Tok::String { value, .. } = token.ok()?.0 {
            values.push(value);
        }
    }
    Some(values)
}

/// Whether `dir` holds a file pytest reads as its configuration. An unreadable
/// or unparsable candidate does not separate two projects.
fn has_inifile(root: &Path, dir: &Path) -> bool {
    CONFIG_FILES.iter().any(|(name, format)| {
        matches!(
            read_source(root, &dir.join(name)),
            Source::Text(text) if matches!(format.consider(name, &text), ConfigCandidate::Selected(_))
        )
    })
}

/// Whether `dir` holds a pytest inifile pytest would read (#21870).
pub(super) fn directory_statically_configures_pytest(root: &Path, dir: &Path) -> bool {
    has_inifile(root, dir)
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
    let importable = stem
        .chars()
        .all(|ch| crate::analysis::is_name_letter(ch) || ch == '_');
    if stem.starts_with("test_") || stem.ends_with("_test") {
        return true;
    }
    // unittest collects `TestCase` classes only.
    if (stem == "__init__" || (stem.starts_with("test") && importable)) && unittest_class() {
        return true;
    }
    let Some((_, rules)) = nearest_config_on_chain(chain) else {
        return false;
    };
    !rules.configs.is_empty()
        && rules
            .configs
            .iter()
            .all(|section| section.python_files.is_some())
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
            code.split(|ch: char| !crate::analysis::is_name_letter(ch) && ch != '_')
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
    if let Some(committed) = committed_text_at(&full, MAX_CONFIG_BYTES) {
        return match committed {
            Ok(text) => Source::Text(text),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => Source::Missing,
            Err(_) => Source::Unreadable,
        };
    }
    match std::fs::metadata(&full) {
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Source::Missing,
        Err(_) => Source::Unreadable,
        Ok(meta) if !meta.is_file() => Source::Missing,
        Ok(meta) if meta.len() > MAX_CONFIG_BYTES => Source::Unreadable,
        Ok(_) => std::fs::read_to_string(&full).map_or(Source::Unreadable, Source::Text),
    }
}

/// Extra INI information for wildcard admission only. The first matching
/// section supplies the selectors. Warning filters remain conservative on
/// the whole chain, as in the ordinary reading.
#[derive(Default)]
struct WildcardIni {
    first: Option<IniRules>,
    warning_filter: bool,
}

fn may_block_wildcard(chain: &[(PathBuf, Arc<DirRules>)], test: &PythonTest) -> bool {
    if chain.iter().any(|(_, rules)| {
        rules.wildcard_rules.warning_filter
            || rules
                .configs
                .iter()
                .any(|rule| rule.wildcard_warning_filter)
    }) {
        return true;
    }
    // A section hidden by its comment in tox.ini or setup.cfg can be
    // nearer than the ordinary reading. An empty pytest.ini also wins.
    chain
        .iter()
        .find(|(_, rules)| rules.has_inifile || rules.wildcard_rules.first.is_some())
        .is_some_and(|(dir, rules)| {
            rules.wildcard_rules.first.as_ref().is_some_and(|rule| {
                rule.test_exclusion(test).is_some()
                    || rule
                        .file_exclusion(&relative_to(test.collected_file(), dir))
                        .is_some()
            })
        })
}

/// The collection rules one directory contributes.
#[derive(Default)]
struct DirRules {
    conftest: Option<ConftestRules>,
    configs: Vec<IniRules>,
    /// Whether pytest would read an inifile in this directory, including an
    /// empty `pytest.ini` that sets no options (#21908 review).
    has_inifile: bool,
    wildcard_rules: WildcardIni,
}

impl DirRules {
    fn read(root: &Path, dir: &Path) -> Self {
        let conftest = match read_source(root, &dir.join("conftest.py")) {
            Source::Missing => None,
            Source::Unreadable => Some(ConftestRules::unevaluated()),
            Source::Text(text) => Some(ConftestRules::parse(&text)),
        };
        let (has_inifile, configs, wildcard_rules) = directory_inifile(root, dir);
        Self {
            conftest,
            configs,
            has_inifile,
            wildcard_rules,
        }
    }

    fn is_empty(&self) -> bool {
        !self.has_inifile
            && self.wildcard_rules.first.is_none()
            && self.configs.is_empty()
            && self.conftest.as_ref().is_none_or(ConftestRules::is_inert)
    }

    fn warning_may_fail(&self) -> bool {
        self.configs.iter().any(IniRules::warning_may_fail)
    }

    fn may_run_xfail(&self) -> bool {
        self.conftest
            .as_ref()
            .is_some_and(|rules| rules.may_set_runxfail)
            || self.configs.iter().any(IniRules::may_run_xfail)
    }

    fn file_exclusion(&self, relative: &str, apply_ini_rules: bool) -> Option<&'static str> {
        self.conftest
            .as_ref()
            .and_then(|rules| rules.exclusion(relative))
            .or_else(|| {
                if apply_ini_rules {
                    self.configs
                        .iter()
                        .find_map(|rules| rules.file_exclusion(relative))
                } else {
                    None
                }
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

/// Directory-relative ignores and the optional session item filter of one conftest.
#[derive(Default)]
struct ConftestRules {
    item_filter: Option<ItemFilter>,
    ignore: Vec<String>,
    ignore_glob: Vec<String>,
    // A hook can set config.option.runxfail. This affects the rows a
    // parametrized test runs, independently of file collection (#19032).
    may_set_runxfail: bool,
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
    COLLECT_FILE_HOOK,
    "pytest_pycollect_makeitem",
];

/// The one collection hook read as inert in its plain form
/// ([`additive_collect_file_hook`]).
const COLLECT_FILE_HOOK: &str = "pytest_collect_file";

impl ConftestRules {
    fn unevaluated() -> Self {
        Self {
            unevaluated: true,
            ..Self::default()
        }
    }

    fn is_inert(&self) -> bool {
        !self.may_set_runxfail
            && !self.unevaluated
            && self.ignore.is_empty()
            && self.ignore_glob.is_empty()
            && self.modify_items.is_none()
            && self.added_marks.is_empty()
    }

    fn parse(source: &str) -> Self {
        let mut rules = Self {
            modify_items: ModifyItems::parse(source),
            added_marks: selection::conftest_added_marks(source),
            may_set_runxfail: runxfail_option::may_be_set(source),
            ..Self::default()
        };
        if !source.contains(collection_item_filter::HOOK)
            && !COLLECTION_NAMES.iter().any(|name| source.contains(name))
        {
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
        rules.item_filter = ItemFilter::from_module(source, &module.body);
        if rules.item_filter.is_some() {
            // The whole hook is read there, so no other test is in doubt.
            rules.modify_items = None;
        }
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
        if self.evaluate(stmt, branch) || additive_collect_file_hook(stmt, source) {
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
            // `collect_ignore: list[str] = [...]` binds the list the same way
            // (#21212: tox writes `collect_ignore: Final[list[str]] = []`).
            // The annotation is not evaluated by pytest's collector.
            Stmt::AnnAssign(assign) if assign.simple => {
                let (Some(list), Some(name)) = (
                    assign.value.as_deref().and_then(string_list),
                    switch_name(&assign.target),
                ) else {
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

/// A plain `def pytest_collect_file(...)` (#20293). The hook is not
/// `firstresult`: pytest calls every implementation and collects every
/// collector returned, pytest's own Python-module collector included, so an
/// implementation can add items (a custom file type) and cannot keep pytest
/// from collecting a test module. A decorated implementation is not read,
/// because a hook wrapper sees and may replace the combined result; nor is
/// one whose body names another collection switch.
fn additive_collect_file_hook(stmt: &Stmt, source: &str) -> bool {
    let Stmt::FunctionDef(node) = stmt else {
        return false;
    };
    if node.name.as_str() != COLLECT_FILE_HOOK || !node.decorator_list.is_empty() {
        return false;
    }
    let text = source
        .get(usize::from(node.range.start())..usize::from(node.range.end()))
        .unwrap_or(source);
    COLLECTION_NAMES
        .iter()
        .map(|name| text.matches(name).count())
        .sum::<usize>()
        == 1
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

/// Python's iniconfig strips section comments before matching a header
/// and splits lines at more separators than Rust does. A selector such as
/// testpaths can then exclude the test, even if no warning filter is set.
/// Reuse the collection rules only to withhold a wildcard reading (#21970).
fn hidden_wildcard_rule(format: ConfigFormat, text: &str) -> Option<IniRules> {
    // `lines` already consumes LF and CRLF. Include the other boundaries
    // recognized by Python's `str.splitlines`, including a bare CR.
    const EXTRA: [char; 9] = [
        '\r', '\x0b', '\x0c', '\x1c', '\x1d', '\x1e', '\u{85}', '\u{2028}', '\u{2029}',
    ];
    if text.starts_with('\u{feff}')
        || text
            .lines()
            .any(|line| line.starts_with(char::is_whitespace) && !line.starts_with([' ', '\t']))
    {
        return Some(IniRules::unevaluated());
    }
    if !text.lines().any(|line| {
        line.contains(EXTRA)
            || line.contains('\x1f')
            || (line.starts_with('[') && line.contains(['#', ';']))
    }) {
        return None;
    }
    let mut normalized = String::with_capacity(text.len());
    for line in text.lines().flat_map(|line| line.split(EXTRA)) {
        // A newly split continuation can start with any Python whitespace.
        // Make its indentation visible to the space-or-tab INI reader.
        if line.starts_with(char::is_whitespace) {
            normalized.push(' ');
        }
        let content = match line.split_once(['#', ';']) {
            Some((section, _)) if line.starts_with('[') => section,
            _ => line,
        };
        // Python treats U+001F as whitespace in indentation and around
        // keys and values. U+001C through U+001E already split lines above.
        normalized.extend(
            content
                .chars()
                .map(|ch| if ch == '\x1f' { ' ' } else { ch }),
        );
        normalized.push('\n');
    }
    format.rules(&normalized).into_iter().next()
}

fn directory_inifile(root: &Path, dir: &Path) -> (bool, Vec<IniRules>, WildcardIni) {
    let mut wildcard_rules = WildcardIni::default();
    let selected = select_directory_inifile_with(root, dir, |format, text| {
        if let Some(rule) = hidden_wildcard_rule(format, text) {
            // An unsupported selector alone cannot hide a warning action.
            wildcard_rules.warning_filter |= rule.wildcard_warning_filter
                || (rule.warning_may_fail()
                    && (text.contains("filterwarnings") || text.contains("addopts")));
            wildcard_rules.first.get_or_insert(rule);
        }
    });
    let (has_inifile, configs) = match selected {
        ConfigCandidate::Absent => (false, Vec::new()),
        ConfigCandidate::Unsure => (true, union_directory_configs(root, dir)),
        ConfigCandidate::Selected(configs) => (true, configs),
    };
    (has_inifile, configs, wildcard_rules)
}

/// The first matching pytest config supplies pythonpath entries relative to
/// its directory. Keep the empty inifile distinct from no inifile because the
/// former stops the search for a parent config.
fn select_directory_inifile(root: &Path, dir: &Path) -> ConfigCandidate {
    select_directory_inifile_with(root, dir, |_, _| {})
}

fn select_directory_inifile_with(
    root: &Path,
    dir: &Path,
    mut inspect_ini: impl FnMut(ConfigFormat, &str),
) -> ConfigCandidate {
    for (name, format) in CONFIG_FILES {
        match read_source(root, &dir.join(name)) {
            Source::Missing => {}
            Source::Unreadable => return ConfigCandidate::Unsure,
            Source::Text(text) => {
                if matches!(format, ConfigFormat::Ini(_)) {
                    inspect_ini(format, &text);
                }
                match format.consider(name, &text) {
                    ConfigCandidate::Absent => {}
                    ConfigCandidate::Selected(rules)
                        if rules.iter().any(IniRules::rewrites_config_file) =>
                    {
                        return ConfigCandidate::Unsure;
                    }
                    result => return result,
                }
            }
        }
    }
    ConfigCandidate::Absent
}

/// Workspace import locations applicable to a test's third-party imports.
/// A regular test package is imported from above its top-level package.
/// Configured paths outside the checkout or with an unreadable shape leave
/// library identity unresolved.
pub(super) fn library_import_roots(root: &Path, test_dir: &Path) -> Option<Vec<PathBuf>> {
    let mut roots = vec![root.to_owned(), root.join("src")];
    let module_dir = test_dir
        .ancestors()
        .find(|dir| !is_file_at(&root.join(dir).join("__init__.py")));
    if let Some(dir) = module_dir {
        roots.push(root.join(dir));
    }
    if let Some(project) = test_dir
        .ancestors()
        .find(|dir| super::verify_interpreter::owns_python_project(&root.join(dir)))
    {
        roots.extend([root.join(project), root.join(project).join("src")]);
    }
    for dir in test_dir.ancestors() {
        match select_directory_inifile(root, dir) {
            ConfigCandidate::Absent => continue,
            ConfigCandidate::Unsure => return None,
            ConfigCandidate::Selected(rules) => {
                for rule in rules {
                    if rule.unknown_import_path {
                        return None;
                    }
                    roots.extend(
                        rule.pythonpath
                            .into_iter()
                            .map(|entry| root.join(dir).join(entry)),
                    );
                }
                break;
            }
        }
    }
    roots.sort();
    roots.dedup();
    Some(roots)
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
                let rules = toml_rules(&document, tables);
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
                toml_rules(&document, tables)
            }
        }
    }
}

/// The pytest sections a TOML document writes. `[tool.pytest.ini_options]`
/// makes `tool.pytest` a table too: with nothing else in it, that table is not
/// a second section that leaves `python_files` at its default (#22812).
fn toml_rules(document: &toml::Table, tables: &[&[&str]]) -> Vec<IniRules> {
    tables
        .iter()
        .filter_map(|path| toml_table(document, path))
        .filter(|table| table.len() != 1 || !table.contains_key("ini_options"))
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
    pythonpath: Vec<String>,
    unknown_import_path: bool,
    python_files: Option<Vec<String>>,
    python_classes: Option<Vec<String>>,
    python_functions: Option<Vec<String>>,
    testpaths: Option<Vec<String>>,
    norecursedirs: Option<Vec<String>>,
    /// `filterwarnings` holds an `error` entry, or `addopts` a `-W`.
    warnings_filtered: bool,
    /// A `filterwarnings` action may stop collection before a wildcard assertion.
    wildcard_warning_filter: bool,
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
    /// The fixture registry can be changed by a configured pytest plugin.
    configures_plugins: bool,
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

    /// Whether this section may collect a function that is not named
    /// `test...` (#22204).
    fn may_collect_other_functions(&self) -> bool {
        self.python_functions.is_some() || self.unevaluated
    }

    /// Whether a warning may fail a test under this section.
    fn warning_may_fail(&self) -> bool {
        self.warnings_filtered || self.unevaluated
    }

    fn from_options(options: BTreeMap<String, Option<Vec<String>>>) -> Self {
        let mut rules = Self::default();
        for (key, words) in options {
            let slot = match key.as_str() {
                "pythonpath" | "python_paths" => {
                    match words {
                        Some(entries)
                            if entries.iter().all(|entry| {
                                entry == "."
                                    || (!entry.contains([':', '$', '{', '}'])
                                        && normalize_entry(entry)
                                            .is_some_and(|p| plain_relative_path(&p)))
                            }) =>
                        {
                            rules.pythonpath.extend(entries)
                        }
                        _ => rules.unknown_import_path = true,
                    }
                    continue;
                }
                "python_files" => &mut rules.python_files,
                "python_classes" => &mut rules.python_classes,
                "filterwarnings" => {
                    // Pytest accepts prefixes of "error". Read each line even
                    // when apostrophes in two filter messages made split_args
                    // group the intervening action into one word (#21970).
                    rules.wildcard_warning_filter = words.as_ref().is_some_and(|words| {
                        words.iter().flat_map(|word| word.lines()).any(|line| {
                            matches!(
                                line.split(':').next().map(str::trim),
                                Some("e" | "er" | "err" | "erro" | "error")
                            )
                        })
                    });
                    rules.warnings_filtered |= words.is_none_or(|words| {
                        words
                            .iter()
                            .any(|word| word.trim_start().starts_with("error"))
                    });
                    continue;
                }
                "python_functions" => &mut rules.python_functions,
                "testpaths" => &mut rules.testpaths,
                "norecursedirs" => &mut rules.norecursedirs,
                "required_plugins" => {
                    rules.configures_plugins = true;
                    continue;
                }
                "addopts" => {
                    match words {
                        Some(words) => rules.scan_addopts(&words),
                        None => {
                            rules.unknown_import_path = true;
                            rules.unevaluated = true;
                        }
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
        self.configures_plugins |= words.iter().any(|word| word.starts_with("-p"));
        let mut index = 0;
        while index < words.len() {
            let word = &words[index];
            index += 1;
            if word.starts_with("-o") || word.starts_with("--override-ini") {
                self.unknown_import_path = true;
            }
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
        self.warnings_filtered |= words
            .iter()
            .any(|word| word.starts_with("-W") || word.starts_with("--pythonwarnings"));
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

    /// Whether pytest may load the conftest of the folder `relative`. It loads
    /// one above a `testpaths` entry too, so only a folder beside every entry,
    /// or one that is ignored or not recursed into, is out.
    fn may_enter(&self, relative: &str) -> bool {
        if matches!(
            self.file_exclusion(&format!("{relative}/-")),
            Some(IGNORE | NORECURSEDIRS)
        ) {
            return false;
        }
        let Some(entries) = &self.testpaths else {
            return true;
        };
        let depth = relative.split('/').count();
        entries.iter().any(|entry| {
            let Some(entry) = normalize_entry(entry) else {
                return true;
            };
            let above: Vec<&str> = entry.split('/').take(depth).collect();
            entry.contains("**")
                || path_glob_matches(&above.join("/"), relative)
                || prefixes(relative)
                    .iter()
                    .any(|prefix| path_glob_matches(&entry, prefix))
        })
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

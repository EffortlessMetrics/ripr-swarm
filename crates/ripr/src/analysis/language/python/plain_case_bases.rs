//! A class whose only unittest case base is a plain project class of that
//! name is not a test class (#17880).
//!
//! Collection reads a base spelled `TestCase` (or another unittest case base
//! name) as unittest's by its name alone. A project can define a plain class
//! with that name, as shared assertion helpers for example, in the test file
//! or in a module the test file imports it from. A subclass whose name does
//! not start with `Test` is then collected by neither unittest nor pytest:
//! no test runs, and no changed behavior is observed through it.
//!
//! This pass runs once every file is read. It drops the unittest tests of a
//! top-level class only on positive evidence, because a dropped test hides a
//! real observation. Every one of these must hold:
//!
//! - the class name does not start with `Test` (pytest would collect it);
//! - the class is bound once at the top level of its file and has no
//!   decorator (one can return a real case class) and no class keyword
//!   (`metaclass=`);
//! - every base, through every class it leads to, is `object` or a class
//!   shown to be plain: a bare name that is a same-file class bound once
//!   before its use, or a name bound once by a top-level `from M import X`
//!   where `M` is a file of this workspace that binds `X` once, by a class
//!   statement; such a class has no decorator, no keyword, and bases that
//!   pass this same rule. One unread base anywhere keeps the class;
//! - at least one base in the test file's own chain spells a unittest case
//!   base name (otherwise collection never read the class as unittest's);
//! - nothing else names the class: no other mention of its name in its own
//!   file outside comments and strings (a `Test*` subclass, an alias, a
//!   test function that calls its methods), and none in any other workspace
//!   file;
//! - no pytest configuration or `conftest.py` above the test file mentions
//!   `python_classes` or `pytest_pycollect_makeitem`, which can make pytest
//!   collect a class by another name.
//!
//! A workspace file that mentions `__subclasses__` keeps every class: a test
//! can run each subclass of the plain base without spelling one.
//!
//! Known limit: a test that finds the class by reflection over a module
//! (`for name in dir(module): getattr(module, name)().test_price()`) runs
//! its methods without naming it, and the class is still dropped.
//!
//! Everything else keeps its reading: a dotted base (`support.TestCase`), a
//! module outside the workspace, a re-exported name, a rebound name, a star
//! import, or a file that does not parse.

use super::owners_tests::{import_source_module, names_unittest_case_base};
use super::related_tests::PythonHiddenCode;
use super::source_facts::parse_module_result;
use super::test_activation::binding_count;
use super::{PythonFramework, PythonTest};
use crate::analysis::committed_source::read_text_at;
use rayon::prelude::*;
use rustpython_parser::ast::{self, Expr, Mod, Stmt};
use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::path::{Path, PathBuf};

mod unrun_bodies;
pub(super) use unrun_bodies::mark_unrun_case_bodies;

/// Bound on base chains; a deeper chain keeps its reading.
const MAX_BASE_DEPTH: usize = 16;

/// Files whose mention of a collection option keeps every class below them.
const COLLECTION_CONFIG_FILES: [&str; 8] = [
    "pytest.ini",
    ".pytest.ini",
    "pytest.toml",
    ".pytest.toml",
    "pyproject.toml",
    "tox.ini",
    "setup.cfg",
    "conftest.py",
];

/// Text that can make pytest collect a class whose name is not `Test*`.
const COLLECTION_OPTIONS: [&str; 2] = ["python_classes", "pytest_pycollect_makeitem"];

/// Drop the unittest tests of classes that only a plain project class named
/// like a unittest case base made look collected.
pub(super) fn drop_tests_of_plain_case_base_classes(
    tests: &mut Vec<PythonTest>,
    sources: &HashMap<PathBuf, String>,
    root: &Path,
) {
    // Only a test this pass can drop makes its file worth a parse.
    let files: BTreeSet<PathBuf> = tests
        .iter()
        .filter(|test| test.framework == PythonFramework::Unittest)
        .filter(|test| {
            test.qualified_name
                .split_once('.')
                .is_some_and(|(class, member)| !class.starts_with("Test") && !member.contains('.'))
        })
        .map(|test| test.collected_file().to_path_buf())
        .collect();
    // A test can reach every subclass of the plain base without spelling
    // one (`for case in TestCase.__subclasses__(): case().test_price()`).
    if files.is_empty() || sources.values().any(|text| text.contains("__subclasses__")) {
        return;
    }
    let mut modules = Modules::with_parsed(sources, &files);
    let mut uncollected: BTreeSet<(PathBuf, String)> = BTreeSet::new();
    for file in files {
        for class in uncollected_classes(&file, &mut modules, root) {
            uncollected.insert((file.clone(), class));
        }
    }
    if uncollected.is_empty() {
        return;
    }
    tests.retain(|test| {
        test.framework != PythonFramework::Unittest
            || test
                .qualified_name
                .split_once('.')
                .is_none_or(|(class, member)| {
                    member.contains('.')
                        || !uncollected
                            .contains(&(test.collected_file().to_path_buf(), class.to_string()))
                })
    });
}

/// Parsed top-level statements per workspace file, read at most once.
struct Modules<'a> {
    sources: &'a HashMap<PathBuf, String>,
    parsed: BTreeMap<PathBuf, Option<Vec<Stmt>>>,
}

impl<'a> Modules<'a> {
    /// The modules with `files`, which the caller is sure to ask for, already
    /// parsed on every core.
    fn with_parsed(sources: &'a HashMap<PathBuf, String>, files: &BTreeSet<PathBuf>) -> Self {
        let parsed = files
            .par_iter()
            .map(|file| (file.clone(), top_level_statements(file, sources)))
            .collect();
        Self { sources, parsed }
    }

    fn statements(&mut self, file: &Path) -> Option<&[Stmt]> {
        if !self.parsed.contains_key(file) {
            let body = top_level_statements(file, self.sources);
            self.parsed.insert(file.to_path_buf(), body);
        }
        self.parsed.get(file).and_then(|body| body.as_deref())
    }
}

fn top_level_statements(file: &Path, sources: &HashMap<PathBuf, String>) -> Option<Vec<Stmt>> {
    let source = sources.get(file)?;
    // A star import can bind any name after the fact.
    if source.contains("import *") {
        return None;
    }
    match parse_module_result(file, source) {
        Ok(Mod::Module(module)) => Some(module.body),
        _ => None,
    }
}

/// The top-level classes of `file` that no runner collects; see the module
/// documentation.
fn uncollected_classes(file: &Path, modules: &mut Modules<'_>, root: &Path) -> Vec<String> {
    let Some(statements) = modules.statements(file).map(<[Stmt]>::to_vec) else {
        return Vec::new();
    };
    let mut found = Vec::new();
    for stmt in &statements {
        let Stmt::ClassDef(class) = stmt else {
            continue;
        };
        let name = class.name.as_str();
        if !name.starts_with("Test")
            && class.decorator_list.is_empty()
            && binding_count(&statements, name) == 1
            && plain_chain(file, &statements, class, modules, 0) == Some(true)
            && !named_elsewhere(file, name, modules.sources)
            && !collection_option_above(file, modules.sources, root)
        {
            found.push(name.to_string());
        }
    }
    found
}

/// `Some` when the whole base chain of `class` is read: no keyword, and every
/// base is `object` or a class shown to be plain the same way. The value
/// says whether a base of this file's chain spells a unittest case base
/// name. `None` when any base is unread.
fn plain_chain(
    file: &Path,
    statements: &[Stmt],
    class: &ast::StmtClassDef,
    modules: &mut Modules<'_>,
    depth: usize,
) -> Option<bool> {
    if depth > MAX_BASE_DEPTH || !class.keywords.is_empty() {
        return None;
    }
    let mut names_case = false;
    for base in &class.bases {
        let Expr::Name(base_name) = base else {
            return None;
        };
        let spelled = base_name.id.as_str();
        if spelled == "object" {
            if binding_count(statements, "object") != 0 {
                return None;
            }
            continue;
        }
        names_case |= names_unittest_case_base(spelled);
        match local_class_before(statements, spelled, class) {
            Some(local) => {
                if !local.decorator_list.is_empty() {
                    return None;
                }
                names_case |= plain_chain(file, statements, local, modules, depth + 1)?;
            }
            None => {
                if !imported_plain_class(file, statements, spelled, modules, depth) {
                    return None;
                }
            }
        }
    }
    Some(names_case)
}

/// The top-level class statement that is the file's one binding of `name`
/// and comes before `user`.
fn local_class_before<'s>(
    statements: &'s [Stmt],
    name: &str,
    user: &ast::StmtClassDef,
) -> Option<&'s ast::StmtClassDef> {
    if binding_count(statements, name) != 1 {
        return None;
    }
    statements
        .iter()
        .take_while(|stmt| !matches!(stmt, Stmt::ClassDef(def) if std::ptr::eq(def, user)))
        .find_map(|stmt| match stmt {
            Stmt::ClassDef(def) if def.name.as_str() == name => Some(def),
            _ => None,
        })
}

/// Whether `alias` is bound once in `file`, by a top-level
/// `from M import X [as alias]`, and `M` is a workspace file whose one
/// binding of `X` is an undecorated class statement with a plain chain.
fn imported_plain_class(
    file: &Path,
    statements: &[Stmt],
    alias: &str,
    modules: &mut Modules<'_>,
    depth: usize,
) -> bool {
    if binding_count(statements, alias) != 1 {
        return false;
    }
    let Some((module, imported)) = statements.iter().find_map(|stmt| {
        let Stmt::ImportFrom(import) = stmt else {
            return None;
        };
        let name = import.names.iter().find(|name| {
            name.asname
                .as_ref()
                .map_or(name.name.as_str(), |asname| asname.as_str())
                == alias
        })?;
        Some((import_source_module(file, import), name.name.to_string()))
    }) else {
        return false;
    };
    if module.is_empty() {
        return false;
    }
    let stem = module.replace('.', "/");
    let module_file = PathBuf::from(format!("{stem}.py"));
    let package_file = PathBuf::from(format!("{stem}/__init__.py"));
    let target = match (
        modules.statements(&module_file).is_some(),
        modules.statements(&package_file).is_some(),
    ) {
        (true, false) => module_file,
        (false, true) => package_file,
        _ => return false,
    };
    let Some(target_statements) = modules.statements(&target).map(<[Stmt]>::to_vec) else {
        return false;
    };
    if binding_count(&target_statements, &imported) != 1 {
        return false;
    }
    target_statements.iter().any(|stmt| match stmt {
        Stmt::ClassDef(def) if def.name.as_str() == imported => {
            def.decorator_list.is_empty()
                && plain_chain(&target, &target_statements, def, modules, depth + 1).is_some()
        }
        _ => false,
    })
}

/// Whether anything but the class statement itself names the class: another
/// mention in its own file outside comments and strings, or any mention in
/// another workspace file. A subclass, an alias or a caller may be collected
/// and run the class's methods.
fn named_elsewhere(file: &Path, name: &str, sources: &HashMap<PathBuf, String>) -> bool {
    sources.iter().any(|(path, text)| {
        let own_file = path == file;
        let mut hidden = PythonHiddenCode::new(text);
        text.match_indices(name).any(|(at, _)| {
            let end = at + name.len();
            let is_word = |ch: char| crate::analysis::is_name_letter(ch) || ch == '_';
            if text[..at].chars().next_back().is_some_and(is_word)
                || text[end..].chars().next().is_some_and(is_word)
            {
                return false;
            }
            if !own_file {
                return true;
            }
            let line_start = text[..at].rfind('\n').map_or(0, |newline| newline + 1);
            let defines = text[line_start..at].trim() == "class";
            !defines && !hidden.hides(at)
        })
    })
}

/// Whether a pytest configuration file or `conftest.py` in the test file's
/// directory or above it, up to the workspace root, mentions an option that
/// changes which classes pytest collects.
fn collection_option_above(file: &Path, sources: &HashMap<PathBuf, String>, root: &Path) -> bool {
    let mut dir = file.parent();
    loop {
        let here = dir.unwrap_or_else(|| Path::new(""));
        for name in COLLECTION_CONFIG_FILES {
            let relative = here.join(name);
            let mentions = |text: &str| {
                COLLECTION_OPTIONS
                    .iter()
                    .any(|option| text.contains(option))
            };
            let found = match sources.get(&relative) {
                Some(text) => mentions(text),
                None => match read_text_at(&root.join(&relative)) {
                    Ok(text) => mentions(&text),
                    // A file that exists but cannot be read may set the option.
                    Err(error) => error.kind() != std::io::ErrorKind::NotFound,
                },
            };
            if found {
                return true;
            }
        }
        match dir {
            Some(parent) if !parent.as_os_str().is_empty() => dir = parent.parent(),
            _ => return false,
        }
    }
}

#[cfg(test)]
mod tests;

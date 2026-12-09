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
//! real observation:
//!
//! - the class name does not start with `Test` (pytest would collect it);
//! - the class is bound once at the top level of its file and has no class
//!   keyword (`metaclass=`);
//! - at least one base, through same-file bases, spells a unittest case base
//!   name, and every base that does is shown to be plain;
//! - shown to be plain means a bare name that is either a same-file class bound
//!   once before its use, or bound once by a top-level `from M import X`
//!   where `M` is a file of this workspace and binds `X` once, by a class
//!   statement, and in both cases that class has no decorator, no keyword
//!   and no base other than `object` or classes shown plain the same way.
//!
//! Everything else keeps its reading: a dotted base (`support.TestCase`), a
//! module outside the workspace, a re-exported name, a rebound name, a star
//! import in the test file, or a file that does not parse.

use super::owners_tests::{import_source_module, names_unittest_case_base};
use super::source_facts::parse_module_result;
use super::test_activation::binding_count;
use super::{PythonFramework, PythonTest, expr_full_name};
use rustpython_parser::ast::{self, Expr, Mod, Stmt};
use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

/// Bound on same-file base chains; a deeper chain keeps its reading.
const MAX_BASE_DEPTH: usize = 16;

/// Drop the unittest tests of classes that only a plain project class named
/// like a unittest case base made look collected.
pub(super) fn drop_tests_of_plain_case_base_classes<'a>(
    tests: &mut Vec<PythonTest>,
    read_source: impl Fn(&Path) -> Option<&'a str>,
) {
    let files: BTreeSet<PathBuf> = tests
        .iter()
        .filter(|test| test.framework == PythonFramework::Unittest)
        .map(|test| test.file.clone())
        .collect();
    let mut modules = Modules {
        read_source: &read_source,
        parsed: BTreeMap::new(),
    };
    let mut uncollected: BTreeSet<(PathBuf, String)> = BTreeSet::new();
    for file in files {
        for class in uncollected_classes(&file, &mut modules) {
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
                        || !uncollected.contains(&(test.file.clone(), class.to_string()))
                })
    });
}

/// Parsed top-level statements per workspace file, read at most once.
struct Modules<'r, 'a> {
    read_source: &'r dyn Fn(&Path) -> Option<&'a str>,
    parsed: BTreeMap<PathBuf, Option<Vec<Stmt>>>,
}

impl Modules<'_, '_> {
    fn statements(&mut self, file: &Path) -> Option<&[Stmt]> {
        if !self.parsed.contains_key(file) {
            let body = (self.read_source)(file).and_then(|source| {
                // A star import can bind any name after the fact.
                if source.contains("import *") {
                    return None;
                }
                match parse_module_result(file, source) {
                    Ok(Mod::Module(module)) => Some(module.body),
                    _ => None,
                }
            });
            self.parsed.insert(file.to_path_buf(), body);
        }
        self.parsed.get(file).and_then(|body| body.as_deref())
    }
}

/// How a class's bases read for unittest collection.
#[derive(Clone, Copy, PartialEq, Eq)]
enum CaseBases {
    /// No base spells a unittest case base name.
    None,
    /// At least one does, and each is shown to be a plain class.
    AllPlain,
    /// One may be a real unittest case base, or cannot be read.
    Kept,
}

/// The top-level classes of `file` whose unittest collection rests only on
/// classes shown to be plain.
fn uncollected_classes(file: &Path, modules: &mut Modules<'_, '_>) -> Vec<String> {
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
            && binding_count(&statements, name) == 1
            && case_bases(file, &statements, class, modules, 0) == CaseBases::AllPlain
        {
            found.push(name.to_string());
        }
    }
    found
}

fn case_bases(
    file: &Path,
    statements: &[Stmt],
    class: &ast::StmtClassDef,
    modules: &mut Modules<'_, '_>,
    depth: usize,
) -> CaseBases {
    if depth > MAX_BASE_DEPTH || !class.keywords.is_empty() {
        return CaseBases::Kept;
    }
    let mut plain_seen = false;
    for base in &class.bases {
        let Some(full) = expr_full_name(base) else {
            continue;
        };
        if full == "object" {
            continue;
        }
        let bare = matches!(base, Expr::Name(_));
        let names_case = names_unittest_case_base(&full);
        let local = bare
            .then(|| local_class_before(statements, &full, class))
            .flatten();
        let reading = match local {
            Some(local) => match case_bases(file, statements, local, modules, depth + 1) {
                CaseBases::Kept => CaseBases::Kept,
                // A same-file class named like a case base that is not one
                // itself only looked like unittest's.
                _ if names_case => plain_or_kept(is_undecorated(local)),
                other => other,
            },
            None if !names_case => CaseBases::None,
            None if bare => plain_or_kept(imported_plain_class(file, statements, &full, modules)),
            None => CaseBases::Kept,
        };
        match reading {
            CaseBases::Kept => return CaseBases::Kept,
            CaseBases::AllPlain => plain_seen = true,
            CaseBases::None => {}
        }
    }
    if plain_seen {
        CaseBases::AllPlain
    } else {
        CaseBases::None
    }
}

fn plain_or_kept(plain: bool) -> CaseBases {
    if plain {
        CaseBases::AllPlain
    } else {
        CaseBases::Kept
    }
}

fn is_undecorated(class: &ast::StmtClassDef) -> bool {
    class.decorator_list.is_empty()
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

/// Whether `alias` is bound once in the test file, by a top-level
/// `from M import X [as alias]`, and `M` is a workspace file whose one
/// binding of `X` is a plain class statement.
fn imported_plain_class(
    file: &Path,
    statements: &[Stmt],
    alias: &str,
    modules: &mut Modules<'_, '_>,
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
            is_undecorated(def)
                && case_bases(&target, &target_statements, def, modules, 1) == CaseBases::None
                && def.bases.iter().all(|base| {
                    expr_full_name(base).is_some_and(|full| {
                        full == "object"
                            || (matches!(base, Expr::Name(_))
                                && local_class_before(&target_statements, &full, def).is_some())
                    })
                })
        }
        _ => false,
    })
}

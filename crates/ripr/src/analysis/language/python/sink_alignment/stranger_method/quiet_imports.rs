//! Imported functions that cannot run a changed method (#23094).
//!
//! ```python
//! from .utils import format_filename
//!
//! class FileError(ClickException):
//!     def __init__(self, filename):
//!         self.ui_filename = format_filename(filename)
//! ```
//!
//! `format_filename` only calls `os` and `str` methods, so a `FileError` still
//! has nothing to do with the changed `NoSuchOption.format_message`. The
//! function is read in its own file, and so is what it calls, through further
//! imports. A module object, a class, the changed file itself and anything
//! unread is no such name.

use super::super::super::PythonOwner;
use super::super::super::file_class_ancestry::file_class_ancestors;
use super::super::super::module_constants::visit_statements;
use super::super::super::module_parse::parse_module_shared;
use super::super::super::module_value::names_stdlib_module;
use super::super::super::owners_tests::import_source_module;
use super::super::super::related_tests::owner_module_paths;
use super::way_out::{WayOut, standard};
use super::{chain_of, top_level_classes};
use rustpython_parser::ast::{Mod, Stmt};
use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::path::{Path, PathBuf};

/// Functions read for one name before giving up.
const MAX_READ: usize = 40;

/// Sets `quiet_imports` on each method of a changed file whose name another
/// class of the file defines too.
pub(in crate::analysis::language::python) fn mark_quiet_imports<'c>(
    owners: &mut [PythonOwner],
    changed: impl Iterator<Item = &'c Path>,
    sources: &HashMap<PathBuf, String>,
) {
    let mut modules = None;
    for file in changed {
        let mut classes: BTreeMap<String, BTreeSet<String>> = BTreeMap::new();
        for owner in owners.iter().filter(|owner| owner.file == file) {
            if !owner.class_path.is_empty() {
                classes
                    .entry(owner.name.clone())
                    .or_default()
                    .insert(owner.class_path.clone());
            }
        }
        classes.retain(|_, classes| classes.len() > 1);
        if classes.is_empty() {
            continue;
        }
        let modules = modules.get_or_insert_with(|| Modules::of(sources));
        for method in classes.keys() {
            let quiet = modules.quiet_names(file, method);
            for owner in owners.iter_mut().filter(|owner| {
                owner.file == file && owner.name == *method && !owner.class_path.is_empty()
            }) {
                owner.quiet_imports = quiet.clone();
            }
        }
    }
}

/// The workspace files, each with its dotted path.
struct Modules<'s> {
    files: Vec<(String, &'s Path, &'s str)>,
}

/// Where an import takes a name from.
enum Origin {
    /// No file of the project: a library cannot name the project's class.
    Library,
    /// This name of this file.
    File(PathBuf, String),
    Unread,
}

impl<'s> Modules<'s> {
    fn of(sources: &'s HashMap<PathBuf, String>) -> Self {
        let files = sources
            .iter()
            .filter_map(|(file, source)| {
                let dotted = owner_module_paths(file).into_iter().next()?;
                Some((format!(".{dotted}."), file.as_path(), source.as_str()))
            })
            .collect();
        Self { files }
    }

    /// The imported names of `file` that cannot run a method called `method`
    /// of a class of `file`.
    fn quiet_names(&self, file: &Path, method: &str) -> Vec<String> {
        let used = self.used_by_classes(file, method).unwrap_or_default();
        if used.is_empty() {
            return Vec::new();
        }
        let origins = self.origins(file).unwrap_or_default();
        used.into_iter()
            .filter(|name| {
                origins
                    .get(name)
                    .is_some_and(|origins| self.quiet(origins, file, method))
            })
            .collect()
    }

    /// The imported names that the method may use on some class of `file`.
    fn used_by_classes(&self, file: &Path, method: &str) -> Option<BTreeSet<String>> {
        let parsed = parse_module_shared(file, self.source(file)?).ok()?;
        let Mod::Module(module) = parsed.as_ref() else {
            return None;
        };
        let classes = top_level_classes(&module.body);
        let ancestors = file_class_ancestors(&module.body);
        let way_out = WayOut::read(&module.body, method);
        let used = classes
            .keys()
            .filter_map(|name| way_out.of_class(&chain_of(name, &ancestors, &classes)));
        Some(used.flatten().collect())
    }

    fn quiet(&self, origins: &[Origin], changed: &Path, method: &str) -> bool {
        let mut pending: Vec<(PathBuf, String)> = Vec::new();
        let mut read: BTreeSet<(PathBuf, String)> = BTreeSet::new();
        if !follow(origins, &mut pending) {
            return false;
        }
        while let Some(next) = pending.pop() {
            let (file, name) = (next.0.clone(), next.1.clone());
            if !read.insert(next) {
                continue;
            }
            if file == changed || read.len() > MAX_READ {
                return false;
            }
            let Some(used) = self.used_by(&file, &name, method) else {
                return false;
            };
            if used.is_empty() {
                continue;
            }
            let Some(origins) = self.origins(&file) else {
                return false;
            };
            if !used.iter().all(|name| {
                origins
                    .get(name)
                    .is_some_and(|origins| follow(origins, &mut pending))
            }) {
                return false;
            }
        }
        true
    }

    /// The imported names that a call of the function `name` of `file` may use.
    fn used_by(&self, file: &Path, name: &str, method: &str) -> Option<BTreeSet<String>> {
        let parsed = parse_module_shared(file, self.source(file)?).ok()?;
        let Mod::Module(module) = parsed.as_ref() else {
            return None;
        };
        WayOut::read(&module.body, method).of_function(name)
    }

    /// Every name the imports of `file` bind, with where each may come from.
    fn origins(&self, file: &Path) -> Option<BTreeMap<String, Vec<Origin>>> {
        let parsed = parse_module_shared(file, self.source(file)?).ok()?;
        let Mod::Module(module) = parsed.as_ref() else {
            return None;
        };
        let mut found: BTreeMap<String, Vec<Origin>> = BTreeMap::new();
        visit_statements(&module.body, &mut |statement| match statement {
            Stmt::Import(import) => {
                for alias in &import.names {
                    let bound = alias.asname.as_ref().unwrap_or(&alias.name).as_str();
                    let root = alias.name.split('.').next().unwrap_or_default();
                    let origin = if self.leads_back(root) {
                        Origin::Unread
                    } else {
                        Origin::Library
                    };
                    let bound = bound.split('.').next().unwrap_or(bound).to_string();
                    found.entry(bound).or_default().push(origin);
                }
            }
            Stmt::ImportFrom(import) => {
                let source = import_source_module(file, import);
                let relative = import
                    .level
                    .as_ref()
                    .is_some_and(|level| level.to_u32() > 0);
                for alias in &import.names {
                    let bound = alias.asname.as_ref().unwrap_or(&alias.name).to_string();
                    let origin = self.origin(&source, alias.name.as_str(), relative);
                    found.entry(bound).or_default().push(origin);
                }
            }
            _ => {}
        });
        Some(found)
    }

    fn origin(&self, module: &str, name: &str, relative: bool) -> Origin {
        let ending = format!(".{module}.");
        let mut files = self
            .files
            .iter()
            .filter(|(dotted, ..)| dotted.ends_with(&ending));
        match (files.next(), files.next()) {
            (Some((_, file, _)), None) => Origin::File(file.to_path_buf(), name.to_string()),
            (None, _) if !relative && !self.leads_back(module) => Origin::Library,
            _ => Origin::Unread,
        }
    }

    /// Whether some file of the project stands at or below `module`, or it is a
    /// standard module that finds one by name (`importlib`).
    fn leads_back(&self, module: &str) -> bool {
        if names_stdlib_module(module) && !standard(module) {
            return true;
        }
        let inside = format!(".{module}.");
        self.files
            .iter()
            .any(|(dotted, ..)| dotted.contains(&inside))
    }

    fn source(&self, file: &Path) -> Option<&'s str> {
        self.files
            .iter()
            .find(|(_, known, _)| *known == file)
            .map(|(.., source)| *source)
    }
}

/// Adds the files and names to read next. `false` when one cannot be read.
fn follow(origins: &[Origin], pending: &mut Vec<(PathBuf, String)>) -> bool {
    origins.iter().all(|origin| match origin {
        Origin::Library => true,
        Origin::File(file, name) => {
            pending.push((file.clone(), name.clone()));
            true
        }
        Origin::Unread => false,
    })
}

//! Package re-export identity for Python owners.
//!
//! Real Python test suites rarely import a function from the file that defines
//! it. `humanize` tests write `import humanize` and call
//! `humanize.naturaldelta(...)`; `more-itertools` tests write
//! `import more_itertools as mi` and call `mi.one(...)`. Both names reach the
//! owner only because the package `__init__.py` re-exports it
//! (`from .time import naturaldelta`, `from .more import *`). Without that
//! link every changed line in such a package reads `no_static_path` although
//! the suite reaches and kills the mutant.
//!
//! This module computes the dotted package paths under which an owner is
//! re-exported, from the `__init__.py` module imports already parsed into the
//! workspace facts. It is bounded and fails closed:
//!
//! - only `from M import ...` re-exports, where `M` is the owner's module (or
//!   an earlier re-exporting module);
//! - an `__init__.py` may do so by name or by star; any other module only by a
//!   top-level import of the name (`app/http.py` with `from .writer import
//!   Writer`, so that `http.Writer` is the class, #21329);
//! - an explicit re-export must keep the owner's name (`import x as y`
//!   renames are not followed);
//! - a star re-export never carries a `_private` name, and when the source
//!   module binds `__all__` at top level, the name must be listed in it (a
//!   binding that is not a literal list/tuple of strings fails closed);
//! - methods and module owners are never re-exported; a method of a
//!   top-level class instead records the packages that re-export its class
//!   (`class_reexport_modules`), which only identify the class in an import;
//! - the chain stops after [`MAX_REEXPORT_HOPS`] modules.
//!
//! The result only widens *which module path* identifies the owner. The
//! relation still requires the test to call the owner's name through that
//! path, so an unrelated name imported from the same package stays unrelated.

use super::module_parse::parse_module_shared;
use super::related_tests::{ProjectNameIndex, owner_module_paths};
use super::sink_alignment::pattern_binds_name;
use super::source_facts::parse_module_result;
use super::{PythonImport, PythonOwner};
use crate::domain::OwnerKind;
use rayon::prelude::*;
use rustpython_parser::ast::{self, Expr, Mod, Stmt};
use std::borrow::Cow;
use std::collections::{BTreeMap, HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::OnceLock;

/// Maximum number of package `__init__.py` hops followed from the owner module.
const MAX_REEXPORT_HOPS: usize = 3;

/// The longest import list of a module whose imports of constants are
/// followed (#23643).
const MAX_CONSTANT_EXPORTER_IMPORTS: usize = 2_000;

/// The most modules importing one constant that are read for it (#23643).
const MAX_CONSTANT_IMPORTERS: usize = 200;

/// One module that may re-export names, and the imports it declares.
struct PackageExporter<'a> {
    file: &'a Path,
    module_paths: Vec<String>,
    imports: &'a [PythonImport],
    /// An `__init__.py`, which may also re-export by star.
    is_init: bool,
    source: Option<&'a str>,
    /// See [`PackageExporter::body`].
    parsed: OnceLock<Option<Vec<Stmt>>>,
    /// See [`PackageExporter::writes_dynamically`].
    dynamic: OnceLock<bool>,
    /// [`replaced_in_package`], which asks nothing about the name an owner
    /// wants, so one answer serves every owner.
    replaced: OnceLock<bool>,
    /// Every name a `global` statement of the module lists: a call of a
    /// function that declares a name global may replace the module's binding.
    globals: OnceLock<Vec<String>>,
    /// [`walrus_names`] of the statements, read once for every name.
    walrus_names: OnceLock<HashSet<String>>,
    /// The nested project holding the initializer, when project-relative
    /// names are known (#13737).
    project_root: Option<&'a Path>,
}

impl PackageExporter<'_> {
    /// The module's parsed statements; `None` when its source is unreadable or
    /// unparsable, which fails every re-export closed. Read only for a module
    /// that imports a wanted name.
    fn body(&self) -> Option<&[Stmt]> {
        self.parsed
            .get_or_init(|| match parse_module_result(self.file, self.source?) {
                Ok(Mod::Module(module)) => Some(module.body),
                _ => None,
            })
            .as_deref()
    }

    /// [`writes_namespace_dynamically`] of the module's source, read once for
    /// all the names asked of it.
    fn writes_dynamically(&self, source: &str) -> bool {
        *self
            .dynamic
            .get_or_init(|| writes_namespace_dynamically(source))
    }

    /// Whether a module other than an initializer imports `name` in a
    /// statement of its top level and never replaces it at run time. An import
    /// inside a function binds nothing another module can read.
    fn imports_at_top_level(&self, name: &str) -> bool {
        self.is_init
            || (self.source.is_some_and(|source| {
                !self.writes_dynamically(source) && !source.contains("locals")
            }) && self.body().is_some_and(|body| {
                body.iter().any(|statement| {
                    matches!(statement, Stmt::ImportFrom(import)
                    if import.names.iter().any(|alias| {
                        alias.name.as_str() == name
                            && alias.asname.as_ref().is_none_or(|bound| bound.as_str() == name)
                    }))
                })
            }))
    }

    /// Whether the package initializer `self` may bind its submodule `module`
    /// to anything but that submodule (`http = Client()`, `from .x import
    /// http`) or write to its names (`http.Writer = Fake`), so that `from
    /// package import module` may give something else. A star import may bring
    /// any name and counts.
    fn may_replace_submodule(&self, module: &str) -> bool {
        self.rebinds(module)
            || self.source.is_none_or(|source| {
                self.writes_dynamically(source) || stores_attribute_of(source, module)
            })
            || self.imports.iter().any(|import| {
                import.imported == "*"
                    || (import.alias == module
                        && !(import.imported == module
                            && self.module_paths.contains(&import.source_module)))
            })
    }

    /// Whether the exporter binds `name` other than through a top-level
    /// import (an assignment, `:=`, `del`, loop, `with` or `case` target, a
    /// `global` name of a function, or any binding in a conditional block).
    /// Python keeps the last binding and this reader does not order them, so
    /// any such binding fails closed.
    fn rebinds(&self, name: &str) -> bool {
        self.body()
            .is_none_or(|body| body.iter().any(|stmt| stmt_binds(stmt, name, false)))
            || self.source.is_some_and(|source| {
                self.globals
                    .get_or_init(|| {
                        // Read from the statements: a line reading misses
                        // `def f(): global x` and a continued line, and
                        // takes prose in a comment for a declaration.
                        let mut names = Vec::new();
                        super::module_constants::collect_global_declarations(
                            self.body().unwrap_or_default(),
                            &mut names,
                        );
                        names
                    })
                    .iter()
                    .any(|declared| declared == name)
                    || (source.contains(":=")
                        && self
                            .walrus_names
                            .get_or_init(|| self.body().map(walrus_names).unwrap_or_default())
                            .contains(name))
            })
    }
}

/// Collects the exporters (module owners) from the workspace owners.
fn package_exporters<'o, 's: 'o>(
    owners: &'o [PythonOwner],
    source_of: &impl Fn(&Path) -> Option<&'s str>,
    project: Option<&'o ProjectNameIndex>,
) -> Vec<PackageExporter<'o>> {
    owners
        .iter()
        .filter(|owner| owner.is_module_owner())
        .map(|owner| PackageExporter {
            file: &owner.file,
            module_paths: owner_module_paths(&owner.file),
            imports: &owner.imports,
            project_root: project.and_then(|project| project.project_root_of(&owner.file)),
            is_init: is_package_init(&owner.file),
            source: source_of(&owner.file),
            parsed: OnceLock::new(),
            dynamic: OnceLock::new(),
            replaced: OnceLock::new(),
            globals: OnceLock::new(),
            walrus_names: OnceLock::new(),
        })
        .collect()
}

/// Parses, on the rayon workers, the exporters the owner loop is about to ask
/// for their statements: those that import an owner's name from a module
/// spelled like the owner's file. The loop asks its own questions unchanged and
/// reads whatever this left out itself.
fn read_ahead(owners: &[PythonOwner], exporters: &[PackageExporter<'_>]) {
    let mut modules_by_name: HashMap<&str, HashSet<&str>> = HashMap::new();
    for owner in owners {
        if owner.is_module_owner() || owner.qualified_name != owner.name {
            continue;
        }
        let module = if is_package_init(&owner.file) {
            owner.file.parent().and_then(Path::file_name)
        } else {
            owner.file.file_stem()
        };
        if let Some(module) = module.and_then(|module| module.to_str()) {
            modules_by_name
                .entry(owner.name.as_str())
                .or_default()
                .insert(module);
        }
    }
    let wanted: Vec<(&PackageExporter<'_>, &str)> = exporters
        .iter()
        .filter_map(|exporter| {
            let import = exporter.imports.iter().find(|import| {
                import.alias == import.imported
                    && modules_by_name
                        .get(import.imported.as_str())
                        .is_some_and(|modules| {
                            let module = import.source_module.rsplit('.').next();
                            module.is_some_and(|module| modules.contains(module))
                        })
            })?;
            Some((exporter, import.imported.as_str()))
        })
        .collect();
    let token = crate::analysis::cancellation::current_token();
    wanted.par_iter().for_each(|(exporter, name)| {
        crate::analysis::cancellation::with_optional_token(token.as_ref(), || {
            if exporter.imports_at_top_level(name) {
                // Fills what the loop's own calls read for any name.
                exporter.rebinds(name);
            }
        });
    });
}

/// Sets `reexport_modules` on every owner, taking the package exporters from
/// the same owner set (diff mode reads the whole workspace up front).
///
/// `source_of` returns the source text of a workspace file; it is used only to
/// honor a declared `__all__` on a star re-export.
/// `star_facts_of` supplies a file's persisted [`PrimedStarFacts`], when the
/// source-fact pass computed them.
pub(super) fn apply_package_reexports<'s>(
    owners: &mut [PythonOwner],
    source_of: impl Fn(&Path) -> Option<&'s str>,
    star_facts_of: &(dyn Fn(&Path) -> Option<&'s PrimedStarFacts> + Sync),
    project: Option<&ProjectNameIndex>,
    known_files: &[PathBuf],
) {
    let init_owners: Vec<PythonOwner> = owners
        .iter()
        .filter(|owner| {
            owner.is_module_owner()
                && (is_package_init(&owner.file)
                    || (!owner.imports.is_empty() && !super::is_test_file(&owner.file)))
        })
        .cloned()
        .collect();
    let definitions =
        TopLevelDefinitions::from_owners(owners.iter(), project).with_files(known_files, project);
    apply_with(
        owners,
        &init_owners,
        &definitions,
        source_of,
        star_facts_of,
        project,
    );
}

/// Sets `reexport_modules` on `owners` from separately loaded package
/// `__init__.py` module owners (repo mode loads one production file at a time,
/// so top-level definitions come from `owners`, the initializers, and
/// `definition_owners`: the owners of the modules the initializers
/// star-import).
pub(super) fn apply_package_reexports_from<'s>(
    owners: &mut [PythonOwner],
    init_owners: &[PythonOwner],
    definition_owners: &[PythonOwner],
    source_of: impl Fn(&Path) -> Option<&'s str>,
    project: Option<&ProjectNameIndex>,
    known_files: &[PathBuf],
) {
    let definitions = TopLevelDefinitions::from_owners(
        owners.iter().chain(init_owners).chain(definition_owners),
        project,
    )
    .with_files(known_files, project);
    apply_with(
        owners,
        init_owners,
        &definitions,
        source_of,
        &|_| None,
        project,
    );
}

fn apply_with<'s>(
    owners: &mut [PythonOwner],
    init_owners: &[PythonOwner],
    definitions: &TopLevelDefinitions,
    source_of: impl Fn(&Path) -> Option<&'s str>,
    star_facts_of: &(dyn Fn(&Path) -> Option<&'s PrimedStarFacts> + Sync),
    project: Option<&ProjectNameIndex>,
) {
    let exporters = package_exporters(init_owners, &source_of, project);
    let mut star_exports = StarExports {
        source_of,
        declared: HashMap::new(),
        bodies: HashMap::new(),
        dynamic: HashMap::new(),
        primed: HashMap::new(),
        bound: HashMap::new(),
    };
    star_exports.prime(
        owners
            .iter()
            .filter(|owner| !owner.name.starts_with('_') && !owner.is_module_owner())
            .map(|owner| (owner.file.as_path(), owner.name.as_str())),
        star_facts_of,
    );
    // Only an exporter importing `name` itself or `*` can re-export `name`
    // (`imports_name`), so each owner visits those exporters alone, in their
    // original order: visiting the rest changed nothing and made the pass
    // owners x exporters on large workspaces (#10735).
    let mut by_imported: HashMap<&str, Vec<usize>> = HashMap::new();
    for (index, exporter) in exporters.iter().enumerate() {
        for import in exporter.imports {
            let indexes = by_imported.entry(import.imported.as_str()).or_default();
            if indexes.last() != Some(&index) {
                indexes.push(index);
            }
        }
    }
    // The owner loop asks `binds_once` for each name a plain module imports.
    star_exports.prime_bound(
        owners
            .iter()
            .filter(|owner| {
                by_imported
                    .get(owner.name.as_str())
                    .is_some_and(|indexes| indexes.iter().any(|index| !exporters[*index].is_init))
            })
            .map(|owner| (owner.file.as_path(), owner.name.as_str())),
    );
    // Only an initializer re-exports by star.
    let star: Vec<usize> = by_imported
        .get("*")
        .into_iter()
        .flatten()
        .copied()
        .filter(|index| exporters[*index].is_init)
        .collect();
    let initializers: HashMap<&Path, &PackageExporter<'_>> = exporters
        .iter()
        .filter(|exporter| exporter.is_init)
        .filter_map(|exporter| Some((exporter.file.parent()?, exporter)))
        .collect();
    read_ahead(owners, &exporters);
    let stored = stored_attributes(exporters.iter().filter_map(|exporter| exporter.source));
    for owner in owners.iter_mut() {
        owner.star_exported = !owner.name.starts_with('_')
            && !owner.is_module_owner()
            && star_exports.exports(&owner.file, &owner.name)
            && star_exports.binds_once(&owner.file, &owner.name);
        let mut candidates: Vec<usize> = by_imported
            .get(owner.name.as_str())
            .into_iter()
            .flatten()
            .chain(&star)
            .copied()
            .collect();
        candidates.sort_unstable();
        candidates.dedup();
        let candidates: Vec<&PackageExporter<'_>> = candidates
            .into_iter()
            .map(|index| &exporters[index])
            // A plain module must import a name its source binds once: a
            // second definition or a later assignment is what it then holds.
            .filter(|exporter| {
                exporter.is_init
                    || (star_exports.binds_once(&owner.file, &owner.name)
                        && !stored.contains(owner.name.as_str())
                        && !*exporter
                            .replaced
                            .get_or_init(|| replaced_in_package(exporter, &initializers)))
            })
            .collect();
        owner.reexport_modules =
            package_reexport_modules(owner, &candidates, definitions, &mut star_exports, project);
        owner.importing_modules = candidates
            .iter()
            .filter(|exporter| !exporter.is_init)
            .flat_map(|exporter| &exporter.module_paths)
            .filter(|module| owner.reexport_modules.contains(module))
            .cloned()
            .collect();
    }
    apply_constant_reexports(
        owners,
        &ExporterIndex {
            exporters: &exporters,
            stored: &stored,
            initializers: &initializers,
        },
        definitions,
        &mut star_exports,
        project,
    );
    apply_class_reexports(owners, &star_exports.source_of);
}

/// The exporters of one pass and what the owner loop worked out about them.
#[derive(Clone, Copy)]
struct ExporterIndex<'a, 'e> {
    exporters: &'a [PackageExporter<'e>],
    /// Names some exporter stores as an attribute.
    stored: &'a HashSet<&'a str>,
    /// Package directory -> its initializer.
    initializers: &'a HashMap<&'a Path, &'a PackageExporter<'e>>,
}

/// Sets `constant_reexport_modules` on each module owner (#23643): for a
/// top-level name of the module that is no function or class, the modules
/// that import it from there by that name. Only a name some exporter imports
/// explicitly from the module's own path is asked about, and only one the
/// module binds exactly once, and only through explicit imports.
fn apply_constant_reexports<'s, F: Fn(&Path) -> Option<&'s str>>(
    owners: &mut [PythonOwner],
    index: &ExporterIndex<'_, '_>,
    definitions: &TopLevelDefinitions,
    star_exports: &mut StarExports<'s, F>,
    project: Option<&ProjectNameIndex>,
) {
    let ExporterIndex {
        exporters,
        stored,
        initializers,
    } = *index;
    // (source module path, name) -> the exporters that import the name from
    // that path as itself. An exporter with a very long import list is left
    // out: its bindings are scanned once per name, which would make a
    // generated initializer cost its imports squared.
    let mut importers: HashMap<(&str, &str), Vec<usize>> = HashMap::new();
    let mut asked: HashMap<&str, Vec<&str>> = HashMap::new();
    for (at, exporter) in exporters.iter().enumerate() {
        if exporter.imports.len() > MAX_CONSTANT_EXPORTER_IMPORTS {
            continue;
        }
        for import in exporter.imports {
            if import.imported != "*" && import.alias == import.imported {
                let source = import.source_module.as_str();
                let name = import.imported.as_str();
                let at_source = importers.entry((source, name)).or_default();
                if at_source.last() != Some(&at) {
                    at_source.push(at);
                }
                let names = asked.entry(source).or_default();
                if !names.contains(&name) {
                    names.push(name);
                }
            }
        }
    }
    if asked.is_empty() {
        return;
    }
    let defined: HashSet<(&Path, &str)> = owners
        .iter()
        .filter(|owner| !owner.is_module_owner())
        .map(|owner| (owner.file.as_path(), owner.name.as_str()))
        .collect();
    // First name of a dotted path -> every known file that is a module or
    // package of that name, wherever it lies.
    let mut top_level: HashMap<&str, Vec<&Path>> = HashMap::new();
    for file in definitions.files_by_module.values().flatten() {
        let stem = file.file_stem().and_then(|stem| stem.to_str());
        let name = if stem == Some("__init__") {
            file.parent()
                .and_then(Path::file_name)
                .and_then(|name| name.to_str())
        } else {
            stem
        };
        if let Some(name) = name {
            let files = top_level.entry(name).or_default();
            if !files.contains(&file.as_path()) {
                files.push(file.as_path());
            }
        }
    }
    let mut found: Vec<(usize, String, Vec<String>)> = Vec::new();
    for (owner_at, owner) in owners.iter().enumerate() {
        if !owner.is_module_owner() || super::is_test_file(&owner.file) {
            continue;
        }
        let own_paths = owner_module_paths(&owner.file);
        let mut names: Vec<&str> = own_paths
            .iter()
            .filter_map(|path| asked.get(path.as_str()))
            .flatten()
            .copied()
            .collect();
        names.sort_unstable();
        names.dedup();
        for name in names {
            // A name some module stores as an attribute (`pkg.LIMIT = 9`)
            // may be another value by the time a test reads it.
            if stored.contains(name)
                || defined.contains(&(owner.file.as_path(), name))
                || !star_exports.binds_once(&owner.file, name)
            {
                continue;
            }
            // Only the exporters that import the name from the module, or
            // from one of those, and so on: each step is one lookup.
            let mut chain: Vec<usize> = Vec::new();
            let mut followed: Vec<&str> = Vec::new();
            let mut frontier: Vec<&str> = own_paths.iter().map(String::as_str).collect();
            for _ in 0..MAX_REEXPORT_HOPS {
                let mut next: Vec<&str> = Vec::new();
                for path in frontier {
                    // A module path that a second file of the workspace also
                    // answers to (another project's `core.m`) may be that
                    // file for the importing module.
                    if definitions.module_files(path).len() > 1 {
                        continue;
                    }
                    if importers.contains_key(&(path, name)) && !followed.contains(&path) {
                        followed.push(path);
                    }
                    for &at in importers.get(&(path, name)).into_iter().flatten() {
                        if !chain.contains(&at) {
                            chain.push(at);
                            next.extend(exporters[at].module_paths.iter().map(String::as_str));
                        }
                    }
                }
                if next.is_empty() {
                    break;
                }
                frontier = next;
            }
            // A name that very many modules import is not followed: each
            // importer is read for its other bindings of the name.
            if chain.len() > MAX_CONSTANT_IMPORTERS {
                continue;
            }
            chain.sort_unstable();
            let candidates: Vec<&PackageExporter<'_>> = chain
                .into_iter()
                .map(|at| &exporters[at])
                .filter(|exporter| {
                    exporter.is_init
                        || !*exporter
                            .replaced
                            .get_or_init(|| replaced_in_package(exporter, initializers))
                })
                .collect();
            let modules = name_reexport_modules(
                name,
                &owner.file,
                &candidates,
                definitions,
                star_exports,
                project,
            );
            // A path that a second file of the workspace also answers to
            // (another project's `pkg`, a `pkg.py` beside a `src/pkg`) may
            // be that file for the test: nothing is followed then. The same
            // holds for a module or package anywhere in the workspace that
            // has the first name of a followed path and is not on the
            // followed chain itself (`tests/pkg.py` beside the test).
            // Only an exporter the walk accepted is on the chain: one it
            // refused (a second `pkg` that imports the name and then binds
            // it again) names none of the resulting modules.
            let on_chain: Vec<&Path> = std::iter::once(owner.file.as_path())
                .chain(
                    candidates
                        .iter()
                        .filter(|exporter| {
                            exporter
                                .module_paths
                                .iter()
                                .any(|path| modules.contains(path))
                        })
                        .map(|exporter| exporter.file),
                )
                .collect();
            let mut roots: Vec<&str> = modules
                .iter()
                .map(String::as_str)
                .chain(followed.iter().copied())
                .filter_map(|module| module.split('.').next())
                .collect();
            roots.sort_unstable();
            roots.dedup();
            if !modules.is_empty()
                && modules
                    .iter()
                    .all(|module| definitions.module_files(module).len() <= 1)
                && roots.iter().all(|root| {
                    top_level.get(root).is_none_or(|files| {
                        files.iter().all(|file| {
                            on_chain
                                .iter()
                                .any(|chained| is_module_above(file, chained, root))
                        })
                    })
                })
            {
                found.push((owner_at, name.to_string(), modules));
            }
        }
    }
    for (owner_at, name, modules) in found {
        owners[owner_at]
            .constant_reexport_modules
            .insert(name, modules);
    }
}

/// Whether `file` is `on_chain` itself, or a package `__init__.py` above it
/// that answers to `root` alone (`pkg/__init__.py`, `src/pkg/__init__.py`).
/// A package that only a longer path names (`fakes/pkg/__init__.py`) is
/// another `pkg`, even when a module of the chain lies inside it.
fn is_module_above(file: &Path, on_chain: &Path, root: &str) -> bool {
    file == on_chain
        || (file.file_name().and_then(|name| name.to_str()) == Some("__init__.py")
            && file.parent().is_some_and(|dir| on_chain.starts_with(dir))
            && owner_module_paths(file).iter().any(|path| path == root))
}

/// Whether the initializer beside a plain module may bind the module's name to
/// something else.
fn replaced_in_package(
    exporter: &PackageExporter<'_>,
    initializers: &HashMap<&Path, &PackageExporter<'_>>,
) -> bool {
    let Some(module) = exporter.file.file_stem().and_then(|stem| stem.to_str()) else {
        return true;
    };
    exporter
        .file
        .parent()
        .and_then(|directory| initializers.get(directory))
        .is_some_and(|initializer| initializer.may_replace_submodule(module))
}

/// Attribute names some module writes on another object: `api.total = fake`,
/// or a string beside `setattr`. Such a write can replace what a plain module
/// imported, so its name is not followed there. A write on `self` or `cls`
/// changes an instance.
fn stored_attributes<'s>(sources: impl Iterator<Item = &'s str>) -> HashSet<&'s str> {
    let word = |character: char| !(character.is_alphanumeric() || character == '_');
    let mut stored = HashSet::new();
    for line in sources.flat_map(str::lines) {
        if line.contains("setattr") {
            stored.extend(line.split(['"', '\'']).skip(1).step_by(2));
        }
        for (dot, _) in line.match_indices('.') {
            let (Some(before), Some(after)) = (line.get(..dot), line.get(dot + 1..)) else {
                continue;
            };
            let name = after.split(word).next().unwrap_or_default();
            let rest = after.get(name.len()..).unwrap_or_default().trim_start();
            // `a.x = v`, or an unbracketed `a.x, b = v` and `a.x: T = v`.
            let written = (rest.starts_with('=') && !rest.starts_with("=="))
                || (rest.starts_with([',', ':'])
                    && rest.contains('=')
                    && !before.contains(['(', '[', '{', '=']));
            let receiver = before.rsplit(word).next().unwrap_or_default();
            if written && !name.is_empty() && !matches!(receiver, "self" | "cls") {
                stored.insert(name);
            }
        }
    }
    stored
}

/// The names a `:=` anywhere in `body` binds.
fn walrus_names(body: &[Stmt]) -> HashSet<String> {
    let mut names = HashSet::new();
    super::module_constants::visit_exprs_in_statements(body, &mut |expr| {
        // Python takes a plain name only.
        if let Expr::NamedExpr(named) = expr
            && let Expr::Name(target) = named.target.as_ref()
        {
            names.insert(target.id.to_string());
        }
    });
    names
}

/// Whether a line of `source` that names an attribute of `module` also holds
/// an assignment (`http.Writer = Fake`). A keyword argument on such a line
/// counts too.
fn stores_attribute_of(source: &str, module: &str) -> bool {
    let member = format!("{module}.");
    source.lines().any(|line| {
        line.contains(member.as_str())
            && line
                .replace("==", "")
                .replace("!=", "")
                .replace("<=", "")
                .replace(">=", "")
                .contains('=')
    })
}

/// Sets `class_reexport_modules` on each method of a top-level class to that
/// class owner's `reexport_modules`: a method is reached through its class,
/// so the package paths that re-export the class are the ones a `from M
/// import Class` may name. Fails closed (stays empty) for a nested class, a
/// class name the file defines more than once, and a method outside the one
/// definition's lines, and a file that binds the class name again outside the
/// definition (an import or assignment replaces the class the package
/// exports) or whose source is not at hand.
fn apply_class_reexports<'s>(
    owners: &mut [PythonOwner],
    source_of: &impl Fn(&Path) -> Option<&'s str>,
) {
    // (file, class name) -> (definitions seen, index of the first).
    let mut classes: HashMap<(&Path, &str), (usize, usize)> = HashMap::new();
    for (index, owner) in owners.iter().enumerate() {
        if owner.owner_kind.is_none()
            && !owner.is_module_owner()
            && !owner.name.is_empty()
            && owner.qualified_name == owner.name
        {
            classes
                .entry((owner.file.as_path(), owner.name.as_str()))
                .or_insert((0, index))
                .0 += 1;
        }
    }
    // The rebinding scan reads the whole file, so one answer serves every
    // method of the class.
    let mut rebound: HashMap<usize, bool> = HashMap::new();
    let assignments: Vec<(usize, Vec<String>, Vec<String>)> = owners
        .iter()
        .enumerate()
        .filter_map(|(index, owner)| {
            if !matches!(
                owner.owner_kind,
                Some(OwnerKind::Method | OwnerKind::ClassMethod)
            ) || owner.class_path.is_empty()
                || owner.class_path.contains('.')
            {
                return None;
            }
            let &(count, class_index) =
                classes.get(&(owner.file.as_path(), owner.class_path.as_str()))?;
            let class = &owners[class_index];
            (count == 1
                && !class.reexport_modules.is_empty()
                && class.start_line <= owner.start_line
                && owner.end_line <= class.end_line
                && !*rebound
                    .entry(class_index)
                    .or_insert_with(|| rebound_outside_definition(class, source_of(&class.file))))
            .then(|| {
                (
                    index,
                    class.reexport_modules.clone(),
                    class.importing_modules.clone(),
                )
            })
        })
        .collect();
    for (index, modules, importing) in assignments {
        owners[index].class_reexport_modules = modules;
        owners[index].importing_modules = importing;
    }
}

/// Whether the file binds the class's name anywhere outside its one
/// definition. A top-level `Name = wrap(Name)` keeps the class (attrs'
/// `Converter = _add_hash(_add_eq(Converter))`), like a class decorator.
/// Unknown source counts as rebound.
fn rebound_outside_definition(class: &PythonOwner, source: Option<&str>) -> bool {
    let Some(source) = source else {
        return true;
    };
    #[cfg(test)]
    SOURCE_SCANS.with(|count| count.set(count.get() + 1));
    // Top-level statements outside the definition: a line at column 0 opens
    // one, indented and blank lines continue it.
    let mut statements: Vec<String> = Vec::new();
    for (index, line) in source.lines().enumerate() {
        if index + 1 >= class.start_line && index < class.end_line {
            continue;
        }
        let continues = line.is_empty() || line.starts_with([' ', '\t', ')', ']', '}']);
        match statements.last_mut() {
            Some(statement) if continues => {
                statement.push('\n');
                statement.push_str(line);
            }
            _ => statements.push(line.to_string()),
        }
    }
    let rewrap = format!("{} = ", class.name);
    statements.iter().any(|statement| {
        super::related_tests::text_binds_name(statement, &class.name)
            && !statement.strip_prefix(&rewrap).is_some_and(|value| {
                super::module_constants::mentions_identifier(value, &class.name)
            })
    })
}

/// Module paths of every file defining a top-level function or class, by name.
struct TopLevelDefinitions {
    by_name: HashMap<String, Vec<Vec<String>>>,
    /// Every known workspace file by each dotted name it yields, to read a
    /// star source's other bindings (imports, assignments).
    files_by_module: HashMap<String, Vec<PathBuf>>,
}

impl TopLevelDefinitions {
    /// With `project`, a file is also named by its project-relative names
    /// (`from pkg.other import *` in a nested project's initializer), so a
    /// rival star source spelled that way still fails the re-export closed.
    fn from_owners<'a>(
        owners: impl Iterator<Item = &'a PythonOwner>,
        project: Option<&ProjectNameIndex>,
    ) -> Self {
        let mut by_name: HashMap<String, Vec<Vec<String>>> = HashMap::new();
        let mut files_by_module: HashMap<String, Vec<PathBuf>> = HashMap::new();
        for owner in owners {
            let mut paths = owner_module_paths(&owner.file);
            if let Some(project) = project {
                paths.extend(project.project_names_of(&owner.file).iter().cloned());
            }
            for path in &paths {
                let files = files_by_module.entry(path.clone()).or_default();
                if !files.contains(&owner.file) {
                    files.push(owner.file.clone());
                }
            }
            if owner.is_module_owner() || owner.qualified_name != owner.name {
                continue;
            }
            by_name.entry(owner.name.clone()).or_default().push(paths);
        }
        Self {
            by_name,
            files_by_module,
        }
    }

    /// Also names `files`, workspace files that may have no owner (a source
    /// that failed to read or parse), so a rival star import of one is read
    /// for its bindings, and fails closed when it cannot be.
    fn with_files(mut self, files: &[PathBuf], project: Option<&ProjectNameIndex>) -> Self {
        for file in files {
            let mut paths = owner_module_paths(file);
            if let Some(project) = project {
                paths.extend(project.project_names_of(file).iter().cloned());
            }
            for path in paths {
                let known = self.files_by_module.entry(path).or_default();
                if !known.contains(file) {
                    known.push(file.clone());
                }
            }
        }
        self
    }

    /// The workspace files a dotted module name may stand for.
    fn module_files(&self, module: &str) -> &[PathBuf] {
        self.files_by_module.get(module).map_or(&[], Vec::as_slice)
    }

    /// Whether a module named by any of `module` defines `name` at top level.
    fn defines(&self, module: &str, name: &str) -> bool {
        self.by_name
            .get(name)
            .is_some_and(|files| files.iter().any(|paths| paths.iter().any(|p| p == module)))
    }
}

/// The dotted module paths that re-export `owner` under its own name.
fn package_reexport_modules<'s, F: Fn(&Path) -> Option<&'s str>>(
    owner: &PythonOwner,
    exporters: &[&PackageExporter<'_>],
    definitions: &TopLevelDefinitions,
    star_exports: &mut StarExports<'s, F>,
    project: Option<&ProjectNameIndex>,
) -> Vec<String> {
    if owner.is_module_owner()
        || matches!(
            owner.owner_kind,
            Some(OwnerKind::Method | OwnerKind::ClassMethod)
        )
        || owner.qualified_name != owner.name
        || owner.name.is_empty()
    {
        return Vec::new();
    }
    name_reexport_modules(
        owner.name.as_str(),
        &owner.file,
        exporters,
        definitions,
        star_exports,
        project,
    )
}

/// The dotted module paths that import the top-level `name` of `file` under
/// its own name, through at most [`MAX_REEXPORT_HOPS`] modules.
fn name_reexport_modules<'s, F: Fn(&Path) -> Option<&'s str>>(
    name: &str,
    file: &Path,
    exporters: &[&PackageExporter<'_>],
    definitions: &TopLevelDefinitions,
    star_exports: &mut StarExports<'s, F>,
    project: Option<&ProjectNameIndex>,
) -> Vec<String> {
    let mut frontier: Vec<(Vec<String>, PathBuf)> =
        vec![(owner_module_paths(file), file.to_path_buf())];
    let mut visited: Vec<&Path> = Vec::new();
    let mut out: Vec<String> = Vec::new();
    for _ in 0..MAX_REEXPORT_HOPS {
        let mut next: Vec<(Vec<String>, PathBuf)> = Vec::new();
        for exporter in exporters {
            if visited.contains(&exporter.file) || exporter.file == file {
                continue;
            }
            let spelled = frontier_for(&frontier, exporter, project);
            let reexports = spelled.iter().any(|(paths, source_file)| {
                exporter.imports.iter().any(|import| {
                    paths.contains(&import.source_module)
                        && (exporter.is_init || import.imported != "*")
                        && imports_name(import, name, source_file, star_exports)
                })
            }) && exporter.imports_at_top_level(name);
            if reexports
                && !binds_name_elsewhere(exporter, name, &spelled, definitions, star_exports)
            {
                visited.push(exporter.file);
                for path in &exporter.module_paths {
                    if !out.contains(path) {
                        out.push(path.clone());
                    }
                }
                next.push((exporter.module_paths.clone(), exporter.file.to_path_buf()));
            }
        }
        if next.is_empty() {
            break;
        }
        frontier = next;
    }
    out
}

/// The frontier as `exporter` may spell it: each module's repository-relative
/// paths plus, inside one nested project, the project-relative names
/// [`ProjectNameIndex::absolute_import_names`] admits (`from pkg.core import
/// limit` in `svc/b/pkg/__init__.py`, #13737). The package's own paths stay
/// repository-relative; the project pass gives it its project-relative name
/// under the same root gate. An initializer of another project, or outside every
/// nested one, gets the names the module is installed under (#22752).
fn frontier_for<'f>(
    frontier: &'f [(Vec<String>, PathBuf)],
    exporter: &PackageExporter<'_>,
    project: Option<&ProjectNameIndex>,
) -> Cow<'f, [(Vec<String>, PathBuf)]> {
    let Some(project) = project else {
        return Cow::Borrowed(frontier);
    };
    Cow::Owned(
        frontier
            .iter()
            .map(|(paths, file)| {
                let mut paths = paths.clone();
                for name in project.absolute_import_names(file, exporter.project_root) {
                    if !paths.contains(&name) {
                        paths.push(name);
                    }
                }
                (paths, file.clone())
            })
            .collect(),
    )
}

/// Whether the initializer may bind `name` to something other than the
/// frontier's definition: an import of another object under that name
/// (`from .b import f` next to `from .a import f`, `from .b import g as f`,
/// `import f`), a star import from another module that defines `name`, its
/// own top-level definition, or any other binding such as `f = ...`. Python
/// keeps only the last binding; this reader does not order bindings, so any
/// second binding fails closed.
fn binds_name_elsewhere<'s, F: Fn(&Path) -> Option<&'s str>>(
    exporter: &PackageExporter<'_>,
    name: &str,
    frontier: &[(Vec<String>, PathBuf)],
    definitions: &TopLevelDefinitions,
    star_exports: &mut StarExports<'s, F>,
) -> bool {
    let in_frontier = |module: &str| {
        frontier
            .iter()
            .any(|(paths, _)| paths.iter().any(|p| p == module))
    };
    let conflicting_import = exporter.imports.iter().any(|import| {
        if import.imported == "*" {
            // A rival star source may bind `name` by a definition, or by an
            // import or assignment of its own (`from .rival import limit`),
            // which no owner records: read its body, failing closed.
            return !in_frontier(&import.source_module)
                && (definitions.defines(&import.source_module, name)
                    || definitions
                        .module_files(&import.source_module)
                        .iter()
                        .any(|file| star_exports.may_bind(file, name)));
        }
        import.alias == name && (import.imported != name || !in_frontier(&import.source_module))
    });
    conflicting_import
        || exporter.rebinds(name)
        || exporter
            .module_paths
            .iter()
            .any(|module| definitions.defines(module, name))
}

fn imports_name<'s, F: Fn(&Path) -> Option<&'s str>>(
    import: &PythonImport,
    name: &str,
    source_file: &Path,
    star_exports: &mut StarExports<'s, F>,
) -> bool {
    if import.imported == name {
        return import.alias == name;
    }
    import.imported == "*"
        && !name.starts_with('_')
        && star_exports.exports(source_file, name)
        && star_exports.binds_once(source_file, name)
}

/// What a module's `__all__` says about its star export.
#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub(super) enum AllDeclaration {
    /// No top-level `__all__` binding: every public name is exported.
    Absent,
    /// A literal list/tuple of string names (including `+=` extensions).
    Names(Vec<String>),
    /// `__all__` is built in a way this reader does not evaluate, or the
    /// source is unreadable or unparsable: fail closed.
    Unresolved,
}

/// Star-export answers per source module, parsing each module once.
struct StarExports<'s, F: Fn(&Path) -> Option<&'s str>> {
    source_of: F,
    declared: HashMap<PathBuf, AllDeclaration>,
    /// Top-level statements per module, parsed once; `None` when unreadable.
    bodies: HashMap<PathBuf, Option<Vec<Stmt>>>,
    /// [`writes_namespace_dynamically`] per module; true when unreadable.
    dynamic: HashMap<PathBuf, bool>,
    /// Answers for every star-exportable owner's own file, from one parallel
    /// parse per file (#10914); anything else falls back to the lazy maps.
    primed: HashMap<PathBuf, PrimedStarFacts>,
    /// `binds_once` for names `primed` does not answer, because `__all__`
    /// leaves them out or they are private (#20592).
    bound: HashMap<PathBuf, BTreeMap<String, bool>>,
}

/// One module's star-export answers for the names its owners define. A pure
/// function of the file, so the source-fact pass computes it from its own
/// parse and the fact store persists it (#10914).
#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub(super) struct PrimedStarFacts {
    declaration: AllDeclaration,
    /// `binds_once` for each name asked of this file.
    binds_once: BTreeMap<String, bool>,
}

impl PrimedStarFacts {
    /// The answers restricted to `names`, or None when one of them that the
    /// declaration admits was not answered.
    fn for_names(&self, names: &HashSet<&str>) -> Option<Self> {
        let mut binds_once = BTreeMap::new();
        for name in names {
            if !declares(&self.declaration, name) {
                continue;
            }
            binds_once.insert((*name).to_string(), *self.binds_once.get(*name)?);
        }
        Some(Self {
            declaration: self.declaration.clone(),
            binds_once,
        })
    }
}

impl<'s, F: Fn(&Path) -> Option<&'s str>> StarExports<'s, F> {
    /// Answer `exports` and `binds_once` for the files and names the owner
    /// loop asks about, parsing each file once on the rayon workers instead
    /// of twice on the caller (`__all__` and the body were separate parses,
    /// and the dynamic-namespace scan ran once per owner).
    fn prime<'o, 'p>(
        &mut self,
        asked: impl Iterator<Item = (&'o Path, &'o str)>,
        supplied: &(dyn Fn(&Path) -> Option<&'p PrimedStarFacts> + Sync),
    ) {
        let mut names_by_file: HashMap<&Path, HashSet<&str>> = HashMap::new();
        for (file, name) in asked {
            names_by_file.entry(file).or_default().insert(name);
        }
        let work: Vec<(&Path, &'s str, HashSet<&str>)> = names_by_file
            .into_iter()
            .filter_map(|(file, names)| Some((file, (self.source_of)(file)?, names)))
            .collect();
        let token = crate::analysis::cancellation::current_token();
        let primed: Vec<(PathBuf, PrimedStarFacts)> = work
            .par_iter()
            .map(|(file, source, names)| {
                crate::analysis::cancellation::with_optional_token(token.as_ref(), || {
                    let facts = match supplied(file).and_then(|facts| facts.for_names(names)) {
                        Some(facts) => {
                            debug_assert_eq!(
                                facts,
                                primed_star_facts(file, source, names),
                                "{}: supplied star-export facts differ from the source's",
                                file.display()
                            );
                            facts
                        }
                        None => primed_star_facts(file, source, names),
                    };
                    (file.to_path_buf(), facts)
                })
            })
            .collect();
        self.primed.extend(primed);
    }

    /// Answer `binds_once` for the names `primed` has no answer for, parsing
    /// each file once on the rayon workers. Left to the lazy reader they are
    /// parsed one after another on the caller, which also keeps every tree.
    fn prime_bound<'o>(&mut self, asked: impl Iterator<Item = (&'o Path, &'o str)>) {
        let mut names_by_file: HashMap<&Path, HashSet<&str>> = HashMap::new();
        for (file, name) in asked {
            let answered = self
                .primed
                .get(file)
                .is_some_and(|primed| primed.binds_once.contains_key(name));
            if !answered {
                names_by_file.entry(file).or_default().insert(name);
            }
        }
        let work: Vec<(&Path, &'s str, HashSet<&str>)> = names_by_file
            .into_iter()
            .filter_map(|(file, names)| Some((file, (self.source_of)(file)?, names)))
            .collect();
        let token = crate::analysis::cancellation::current_token();
        self.bound = work
            .par_iter()
            .map(|(file, source, names)| {
                crate::analysis::cancellation::with_optional_token(token.as_ref(), || {
                    let parsed = parse_module_shared(file, source).ok();
                    let body = match parsed.as_deref() {
                        Some(Mod::Module(module)) => Some(module.body.as_slice()),
                        _ => None,
                    };
                    let answers = names_bound_once(source, body, names.iter().copied());
                    (file.to_path_buf(), answers)
                })
            })
            .collect();
    }

    /// Whether exactly one top-level statement of `file` binds `name` (its
    /// own definition). A reassignment, a second definition or a conditional
    /// binding means a star import may bind something else, so this reader
    /// fails closed; so does an unreadable module.
    fn binds_once(&mut self, file: &Path, name: &str) -> bool {
        if let Some(answer) = self
            .primed
            .get(file)
            .and_then(|primed| primed.binds_once.get(name))
            .or_else(|| self.bound.get(file).and_then(|names| names.get(name)))
        {
            return *answer;
        }
        #[cfg(test)]
        LAZY_BINDS_ONCE.with(|count| count.set(count.get() + 1));
        let source_of = &self.source_of;
        let body = self.bodies.entry(file.to_path_buf()).or_insert_with(|| {
            source_of(file).and_then(|source| match parse_module_result(file, source) {
                Ok(Mod::Module(module)) => Some(module.body),
                _ => None,
            })
        });
        let dynamic = *self
            .dynamic
            .entry(file.to_path_buf())
            .or_insert_with(|| source_of(file).is_none_or(writes_namespace_dynamically));
        !dynamic
            && body.as_ref().is_some_and(|body| {
                !body.iter().any(is_star_import)
                    && body
                        .iter()
                        .filter(|stmt| stmt_binds(stmt, name, true))
                        .count()
                        == 1
            })
    }

    /// Whether `from file import *` may bind `name` at all: false only when
    /// a literal `__all__` leaves it out, no `__all__` exists and the name is
    /// `_private`, or the readable module binds it
    /// nowhere at top level and star-imports nothing. An unreadable,
    /// unparsable or dynamically written module, or an `__all__` this reader
    /// cannot evaluate, may bind anything.
    fn may_bind(&mut self, file: &Path, name: &str) -> bool {
        let source_of = &self.source_of;
        let declaration =
            self.declared
                .entry(file.to_path_buf())
                .or_insert_with(|| match source_of(file) {
                    Some(source) => all_declaration(file, source),
                    None => AllDeclaration::Unresolved,
                });
        if let AllDeclaration::Names(names) = declaration
            && !names.iter().any(|listed| listed == name)
        {
            return false;
        }
        match declaration {
            AllDeclaration::Unresolved => return true,
            // Without `__all__`, a star import skips `_private` names.
            AllDeclaration::Absent if name.starts_with('_') => return false,
            _ => {}
        }
        let body = self.bodies.entry(file.to_path_buf()).or_insert_with(|| {
            source_of(file).and_then(|source| match parse_module_result(file, source) {
                Ok(Mod::Module(module)) => Some(module.body),
                _ => None,
            })
        });
        *self
            .dynamic
            .entry(file.to_path_buf())
            .or_insert_with(|| source_of(file).is_none_or(writes_namespace_dynamically))
            || body.as_ref().is_none_or(|body| {
                body.iter()
                    .any(|stmt| is_star_import(stmt) || stmt_binds(stmt, name, true))
            })
    }

    fn exports(&mut self, file: &Path, name: &str) -> bool {
        let source_of = &self.source_of;
        let declaration = match self.primed.get(file) {
            Some(primed) => &primed.declaration,
            None => {
                self.declared
                    .entry(file.to_path_buf())
                    .or_insert_with(|| match source_of(file) {
                        Some(source) => all_declaration(file, source),
                        None => AllDeclaration::Unresolved,
                    })
            }
        };
        declares(declaration, name)
    }
}

/// Whether a star import of a module with `declaration` binds `name`.
fn declares(declaration: &AllDeclaration, name: &str) -> bool {
    match declaration {
        AllDeclaration::Absent => true,
        AllDeclaration::Names(names) => names.iter().any(|listed| listed == name),
        AllDeclaration::Unresolved => false,
    }
}

/// Reads the module's top-level `__all__` from the parsed AST. A mention in
/// a comment or docstring is not a declaration; any binding other than a
/// literal list/tuple of strings (or a `+=` of one) is unresolved.
fn all_declaration(file: &Path, source: &str) -> AllDeclaration {
    let Ok(Mod::Module(module)) = parse_module_result(file, source) else {
        return AllDeclaration::Unresolved;
    };
    all_declaration_of(&module.body)
}

/// [`StarExports::exports`] and [`StarExports::binds_once`] for `names` of
/// one readable module, from a single parse: the same answers the lazy path
/// gives from its two.
pub(super) fn primed_star_facts(
    file: &Path,
    source: &str,
    names: &HashSet<&str>,
) -> PrimedStarFacts {
    let body = match parse_module_result(file, source) {
        Ok(Mod::Module(module)) => Some(module.body),
        _ => None,
    };
    primed_star_facts_of(source, body.as_deref(), names)
}

/// [`primed_star_facts`] over an existing parse: `body` is None when the
/// source does not parse.
pub(super) fn primed_star_facts_of(
    source: &str,
    body: Option<&[Stmt]>,
    names: &HashSet<&str>,
) -> PrimedStarFacts {
    let declaration = body.map_or(AllDeclaration::Unresolved, all_declaration_of);
    // A star import asks `binds_once` only for a name `exports` admits, so a
    // name `__all__` excludes is not scanned here; one a plain module imports
    // is answered by `StarExports::prime_bound`.
    let admitted = names
        .iter()
        .copied()
        .filter(|name| declares(&declaration, name));
    let binds_once = names_bound_once(source, body, admitted);
    PrimedStarFacts {
        declaration,
        binds_once,
    }
}

/// [`StarExports::binds_once`] for several names of one module.
fn names_bound_once<'n>(
    source: &str,
    body: Option<&[Stmt]>,
    names: impl Iterator<Item = &'n str>,
) -> BTreeMap<String, bool> {
    // Neither condition depends on the name, so each is checked once.
    let static_body = body
        .filter(|body| !writes_namespace_dynamically(source) && !body.iter().any(is_star_import));
    names
        .map(|name| {
            let once = static_body.is_some_and(|body| {
                body.iter()
                    .filter(|stmt| stmt_binds(stmt, name, true))
                    .count()
                    == 1
            });
            (name.to_string(), once)
        })
        .collect()
}

/// The names [`apply_package_reexports`] asks a file's star-export facts
/// about: its public non-module owners.
pub(super) fn star_export_names(owners: &[PythonOwner]) -> HashSet<&str> {
    owners
        .iter()
        .filter(|owner| !owner.name.starts_with('_') && !owner.is_module_owner())
        .map(|owner| owner.name.as_str())
        .collect()
}

/// The top-level statements that bind `__all__` alone to a literal list or
/// tuple of strings, or add one, and the names it lists after the last of
/// them. None when the declaration is anything else ([`all_declaration_of`]),
/// or adds a list to a tuple, which raises.
pub(super) fn literal_export_statements(body: &[Stmt]) -> Option<(Vec<&Stmt>, Vec<String>)> {
    let AllDeclaration::Names(names) = all_declaration_of(body) else {
        return None;
    };
    let mut statements = Vec::new();
    let mut is_tuple = false;
    for stmt in body {
        match stmt {
            Stmt::Assign(assign) if assign.targets.iter().any(is_all_name) => {
                if assign.targets.len() != 1 {
                    return None;
                }
                is_tuple = assign.value.is_tuple_expr();
            }
            Stmt::AnnAssign(assign) if is_all_name(&assign.target) => {
                is_tuple = assign.value.as_ref()?.is_tuple_expr();
            }
            Stmt::AugAssign(assign) if is_all_name(&assign.target) => {
                if is_tuple && !assign.value.is_tuple_expr() {
                    return None;
                }
            }
            _ => continue,
        }
        statements.push(stmt);
    }
    Some((statements, names))
}

fn all_declaration_of(body: &[Stmt]) -> AllDeclaration {
    let mut declaration = AllDeclaration::Absent;
    for stmt in body {
        let (value, extends) = match stmt {
            Stmt::Assign(assign) if assign.targets.iter().any(is_all_name) => {
                (Some(assign.value.as_ref()), false)
            }
            Stmt::AnnAssign(assign) if is_all_name(&assign.target) => {
                (assign.value.as_deref(), false)
            }
            Stmt::AugAssign(assign) if is_all_name(&assign.target) => {
                if !matches!(assign.op, ast::Operator::Add) {
                    return AllDeclaration::Unresolved;
                }
                (Some(assign.value.as_ref()), true)
            }
            Stmt::Expr(expr) if mutates_all(&expr.value) => return AllDeclaration::Unresolved,
            // An import, `del`, loop target or conditional binding replaces
            // or removes the literal list in a way this reader does not track.
            other if stmt_binds(other, "__all__", true) => return AllDeclaration::Unresolved,
            _ => continue,
        };
        let Some(names) = value.and_then(literal_string_names) else {
            return AllDeclaration::Unresolved;
        };
        declaration = match (declaration, extends) {
            (AllDeclaration::Names(mut existing), true) => {
                existing.extend(names);
                AllDeclaration::Names(existing)
            }
            (AllDeclaration::Absent, true) => return AllDeclaration::Unresolved,
            _ => AllDeclaration::Names(names),
        };
    }
    declaration
}

/// Whether `stmt` binds `name`. Compound statements are searched, since a
/// branch or loop body at module level still binds a module name; function
/// and class bodies are not. Top-level imports count only when `imports` is
/// set (the initializer reader already weighs its own top-level imports);
/// imports inside a block always count.
pub(super) fn stmt_binds(stmt: &Stmt, name: &str, imports: bool) -> bool {
    let target = |expr: &Expr| target_binds(expr, name);
    let block = |body: &[Stmt]| body.iter().any(|stmt| stmt_binds(stmt, name, true));
    match stmt {
        Stmt::Assign(s) => s.targets.iter().any(target),
        Stmt::AnnAssign(s) => target(&s.target),
        Stmt::AugAssign(s) => target(&s.target),
        Stmt::Delete(s) => s.targets.iter().any(target),
        Stmt::FunctionDef(s) => s.name.as_str() == name,
        Stmt::AsyncFunctionDef(s) => s.name.as_str() == name,
        Stmt::ClassDef(s) => s.name.as_str() == name,
        Stmt::Import(s) => imports && s.names.iter().any(|alias| import_binding(alias) == name),
        Stmt::ImportFrom(s) => {
            imports
                && s.names.iter().any(|alias| {
                    alias.name.as_str() != "*"
                        && alias.asname.as_ref().unwrap_or(&alias.name).as_str() == name
                })
        }
        Stmt::For(s) => target(&s.target) || block(&s.body) || block(&s.orelse),
        Stmt::AsyncFor(s) => target(&s.target) || block(&s.body) || block(&s.orelse),
        Stmt::While(s) => block(&s.body) || block(&s.orelse),
        Stmt::If(s) => block(&s.body) || block(&s.orelse),
        Stmt::With(s) => {
            s.items
                .iter()
                .any(|item| item.optional_vars.as_deref().is_some_and(target))
                || block(&s.body)
        }
        Stmt::AsyncWith(s) => {
            s.items
                .iter()
                .any(|item| item.optional_vars.as_deref().is_some_and(target))
                || block(&s.body)
        }
        Stmt::Try(s) => {
            block(&s.body)
                || handlers_bind(&s.handlers, name)
                || block(&s.orelse)
                || block(&s.finalbody)
        }
        Stmt::TryStar(s) => {
            block(&s.body)
                || handlers_bind(&s.handlers, name)
                || block(&s.orelse)
                || block(&s.finalbody)
        }
        Stmt::Match(s) => s
            .cases
            .iter()
            .any(|case| pattern_binds_name(&case.pattern, name) || block(&case.body)),
        _ => false,
    }
}

/// A module-level `from other import *` may bind any public name, so a
/// star import cannot vouch for a single binding. Searches every compound
/// statement, including `except` handlers.
pub(super) fn is_star_import(stmt: &Stmt) -> bool {
    let block = |body: &[Stmt]| body.iter().any(is_star_import);
    match stmt {
        Stmt::ImportFrom(s) => s.names.iter().any(|alias| alias.name.as_str() == "*"),
        Stmt::If(s) => block(&s.body) || block(&s.orelse),
        Stmt::For(s) => block(&s.body) || block(&s.orelse),
        Stmt::AsyncFor(s) => block(&s.body) || block(&s.orelse),
        Stmt::While(s) => block(&s.body) || block(&s.orelse),
        Stmt::With(s) => block(&s.body),
        Stmt::AsyncWith(s) => block(&s.body),
        Stmt::Try(s) => {
            block(&s.body)
                || handlers_have_star_import(&s.handlers)
                || block(&s.orelse)
                || block(&s.finalbody)
        }
        Stmt::TryStar(s) => {
            block(&s.body)
                || handlers_have_star_import(&s.handlers)
                || block(&s.orelse)
                || block(&s.finalbody)
        }
        Stmt::Match(s) => s.cases.iter().any(|case| block(&case.body)),
        _ => false,
    }
}

fn handlers_have_star_import(handlers: &[ast::ExceptHandler]) -> bool {
    handlers.iter().any(|handler| {
        let ast::ExceptHandler::ExceptHandler(handler) = handler;
        handler.body.iter().any(is_star_import)
    })
}

/// Whether the module text can write module names the AST does not show
/// (`globals()[...] = ...`, `globals().update`, `exec`, `vars()`,
/// `__dict__`, `setattr`, `sys.modules`). Scans identifier tokens, so
/// whitespace between the name and its call (`globals ()`) cannot hide a
/// mention; any mention, even in a comment, fails closed.
pub(super) fn writes_namespace_dynamically(source: &str) -> bool {
    #[cfg(test)]
    SOURCE_SCANS.with(|count| count.set(count.get() + 1));
    crate::analysis::work_counts::record_python_text_read(source.len());
    let mut previous = "";
    for token in source
        .split(|c: char| !(crate::analysis::is_name_letter(c) || c == '_'))
        .filter(|token| !token.is_empty())
    {
        if matches!(token, "globals" | "vars" | "exec" | "setattr" | "__dict__")
            || (previous == "sys" && token == "modules")
        {
            return true;
        }
        previous = token;
    }
    false
}

fn handlers_bind(handlers: &[ast::ExceptHandler], name: &str) -> bool {
    handlers.iter().any(|handler| {
        let ast::ExceptHandler::ExceptHandler(handler) = handler;
        handler
            .name
            .as_ref()
            .is_some_and(|bound| bound.as_str() == name)
            || handler.body.iter().any(|stmt| stmt_binds(stmt, name, true))
    })
}

/// The name `import a.b` or `import a.b as c` binds (`a` or `c`).
pub(super) fn import_binding(alias: &ast::Alias) -> &str {
    match &alias.asname {
        Some(asname) => asname.as_str(),
        None => alias.name.as_str().split('.').next().unwrap_or_default(),
    }
}

fn target_binds(expr: &Expr, name: &str) -> bool {
    match expr {
        Expr::Name(bound) => bound.id.as_str() == name,
        Expr::Tuple(tuple) => tuple.elts.iter().any(|elt| target_binds(elt, name)),
        Expr::List(list) => list.elts.iter().any(|elt| target_binds(elt, name)),
        Expr::Starred(starred) => target_binds(&starred.value, name),
        _ => false,
    }
}

fn is_all_name(expr: &Expr) -> bool {
    matches!(expr, Expr::Name(name) if name.id.as_str() == "__all__")
}

/// `__all__.extend(...)`, `__all__.append(...)` and similar calls.
fn mutates_all(expr: &Expr) -> bool {
    let Expr::Call(call) = expr else {
        return false;
    };
    matches!(call.func.as_ref(), Expr::Attribute(attribute) if is_all_name(&attribute.value))
}

fn literal_string_names(expr: &Expr) -> Option<Vec<String>> {
    let elements = match expr {
        Expr::List(list) => &list.elts,
        Expr::Tuple(tuple) => &tuple.elts,
        _ => return None,
    };
    elements
        .iter()
        .map(|element| match element {
            Expr::Constant(constant) => match &constant.value {
                ast::Constant::Str(value) => Some(value.clone()),
                _ => None,
            },
            _ => None,
        })
        .collect()
}

fn is_package_init(file: &Path) -> bool {
    file.file_name().and_then(|name| name.to_str()) == Some("__init__.py")
}

/// Whether a module's star import would bind `name` under its `__all__` rule.
pub(in crate::analysis::language::python) fn star_declares_name(
    file: &Path,
    source: &str,
    name: &str,
) -> bool {
    let Ok(Mod::Module(module)) = parse_module_result(file, source) else {
        return false;
    };
    declares(&all_declaration_of(&module.body), name)
}

#[cfg(test)]
thread_local! {
    /// Whole-source scans on this thread: dynamic writers and rebound classes.
    static SOURCE_SCANS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
    /// Names the owner loop had to work out itself on this thread.
    static LAZY_BINDS_ONCE: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

#[cfg(test)]
mod importing_module_tests;
#[cfg(test)]
mod primed_tests;
#[cfg(test)]
mod scan_count_tests;

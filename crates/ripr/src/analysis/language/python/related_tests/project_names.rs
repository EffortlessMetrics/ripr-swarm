//! Project-relative module names of owners inside nested Python projects
//! (#13675).
//!
//! In a monorepo where each package is its own project (`svc/b/pyproject.toml`)
//! a test imports `svc/b/core.py` as `core`. These names go through the #4566
//! ambiguity record, so a name identifies the owner only for a test under the
//! owner's project root.

use super::super::module_value;
use super::super::source_utils::normalized_path;
use super::{
    AmbiguousSrcModule, PythonOwner, module_name_identifies_owner_for, owner_module_paths,
    path_is_under, rival_roots_for,
};
use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

/// Files whose directory marks a Python project: pytest puts that directory
/// (or a `pythonpath` entry under it) on `sys.path`, so a module below it is
/// importable by its project-relative name.
pub(super) const PYTHON_PROJECT_MARKERS: [&str; 5] = [
    "pyproject.toml",
    "setup.py",
    "setup.cfg",
    "pytest.ini",
    "tox.ini",
];

/// Files whose directory is on `sys.path` while its tests run although no
/// project file says so: a service is run and tested from the directory of
/// its `requirements.txt`, Django from that of `manage.py`, and pytest inserts
/// the directory of a `conftest.py` that is no package. Read only for a file
/// below no [`PYTHON_PROJECT_MARKERS`] directory.
const RUN_DIRECTORY_MARKERS: [&str; 2] = ["requirements.txt", "manage.py"];

/// The project markers of an installable project, whose packages a sibling
/// project installs and imports by their package names (#17534). `pytest.ini`
/// and `tox.ini` only configure a test run.
const INSTALLABLE_PROJECT_MARKERS: [&str; 3] = ["pyproject.toml", "setup.py", "setup.cfg"];

/// The deepest non-root ancestor directory of `file` that `has_marker` admits.
/// The repository root is excluded: its project-relative names are the
/// full dotted paths [`owner_module_paths`] already yields.
fn nearest_project_root(
    file: &Path,
    has_marker: &mut impl FnMut(&Path) -> bool,
) -> Option<PathBuf> {
    let mut dir = file.parent();
    while let Some(current) = dir {
        if current.as_os_str().is_empty() {
            return None;
        }
        if has_marker(current) {
            return Some(current.to_path_buf());
        }
        dir = current.parent();
    }
    None
}

/// The dotted names `file` has relative to its project `root`.
///
/// The repository-root `lib/` import root of [`owner_module_paths`] is not
/// applied: a project's `lib/core.py` is `lib.core`, never `core` (#13698).
/// The `src/` layout root applies at any depth, as it does there.
fn project_relative_module_names(file: &Path, root: &Path) -> Vec<String> {
    let Ok(relative) = file.strip_prefix(root) else {
        return Vec::new();
    };
    let Some(full) = owner_module_paths(relative)
        .into_iter()
        .next()
        .filter(|full| !full.is_empty())
    else {
        // A project-root `__init__.py` is the project itself, not a module
        // named by a bare import (#13737).
        return Vec::new();
    };
    let parts = full.split('.').collect::<Vec<_>>();
    let mut names = vec![full.clone()];
    // Only directory segments are import roots, as in `owner_module_paths`.
    let directory_count = relative.components().count().saturating_sub(1);
    for (idx, part) in parts.iter().enumerate().take(directory_count) {
        if *part == "src" {
            let below = parts.get(idx + 1..).unwrap_or_default().join(".");
            if !below.is_empty() && !names.contains(&below) {
                names.push(below);
            }
        }
    }
    names
}

/// The dotted name `file` has below its source folder `folder`
/// ([`ProjectNameIndex::source_folder`]).
fn source_folder_module_name(file: &Path, folder: &Path) -> Option<String> {
    owner_module_paths(file.strip_prefix(folder).ok()?)
        .into_iter()
        .next()
        .filter(|name| !name.is_empty())
}

/// Records each owner's project-relative module names (`svc/b/core.py` in the
/// project `svc/b` imports as `core`) so a test inside that project resolves
/// `from core import limit`. A project-relative name identifies the owner only
/// for a test under the owner's project root, which also keeps a same-named
/// module of a sibling project from crediting this one. Runs after
/// [`apply_src_module_ambiguity`]; names already recorded there keep their
/// meaning. The workspace passes build the [`ProjectNameIndex`] once and call
/// [`apply_project_module_names_with`]; this one-shot wrapper serves tests.
#[cfg(test)]
pub(in crate::analysis::language::python) fn apply_project_module_names<'a>(
    owners: &mut [PythonOwner],
    source_files: impl Iterator<Item = &'a PathBuf>,
    mut is_present: impl FnMut(&Path) -> bool,
) {
    let mut index = ProjectNameIndex::build(source_files, &mut is_present);
    apply_project_module_names_with(owners, &mut index, is_present);
}

/// The workspace-wide lookups [`apply_project_module_names_with`] reads, built
/// once so a caller applying names file by file does not rebuild them per file.
pub(in crate::analysis::language::python) struct ProjectNameIndex {
    marker_cache: BTreeMap<PathBuf, bool>,
    /// The same for [`RUN_DIRECTORY_MARKERS`] and `conftest.py`.
    run_directory_cache: BTreeMap<PathBuf, bool>,
    /// Whether a directory is a package, for [`Self::source_folder`].
    package_cache: BTreeMap<PathBuf, bool>,
    files_by_module: BTreeMap<String, Vec<(PathBuf, PathBuf)>>,
    /// Package initializers by their repository-relative module path, to find
    /// the file behind each recorded re-exporting package.
    init_files: BTreeMap<String, Vec<PathBuf>>,
    /// Each source file's project root and project-relative names, keyed by
    /// its normalized path.
    names_by_file: BTreeMap<String, (PathBuf, Vec<String>)>,
    /// Every dotted name, repository- or project-relative, mapped to the
    /// normalized paths of the files that yield it.
    files_by_any_name: BTreeMap<String, BTreeSet<String>>,
    /// Every file by each dotted name [`owner_module_paths`] gives it, so a
    /// project-relative name another file also answers to is never taken as
    /// an installed package name.
    files_by_repo_name: BTreeMap<String, Vec<PathBuf>>,
    /// Every file by the last two segments of its repository-relative dotted
    /// path, to find a file whose path ends with an installed package name
    /// under a directory [`owner_module_paths`] does not treat as an import
    /// root (#17879).
    files_by_name_tail: BTreeMap<String, Vec<(PathBuf, String)>>,
    /// Every file by the last segment of its repository-relative dotted path,
    /// to find what else may answer to a package's bare name (#22751).
    files_by_last_name: BTreeMap<String, Vec<PathBuf>>,
    /// The project roots a sibling project may install.
    installable_roots: BTreeSet<PathBuf>,
}

impl ProjectNameIndex {
    pub(in crate::analysis::language::python) fn build<'a>(
        source_files: impl Iterator<Item = &'a PathBuf>,
        mut is_present: impl FnMut(&Path) -> bool,
    ) -> Self {
        let mut index = Self {
            marker_cache: BTreeMap::new(),
            run_directory_cache: BTreeMap::new(),
            package_cache: BTreeMap::new(),
            files_by_module: BTreeMap::new(),
            init_files: BTreeMap::new(),
            names_by_file: BTreeMap::new(),
            files_by_any_name: BTreeMap::new(),
            files_by_repo_name: BTreeMap::new(),
            files_by_name_tail: BTreeMap::new(),
            files_by_last_name: BTreeMap::new(),
            installable_roots: BTreeSet::new(),
        };
        for file in source_files {
            let normalized = normalized_path(file);
            for module in owner_module_paths(file) {
                index
                    .files_by_any_name
                    .entry(module.clone())
                    .or_default()
                    .insert(normalized.clone());
                index
                    .files_by_repo_name
                    .entry(module)
                    .or_default()
                    .push(file.clone());
            }
            if let Some(full) = owner_module_paths(file).into_iter().next()
                && let Some(last) = full.rsplit('.').next()
            {
                index
                    .files_by_last_name
                    .entry(last.to_string())
                    .or_default()
                    .push(file.clone());
            }
            if let Some(full) = owner_module_paths(file).into_iter().next()
                && let Some(tail) = name_tail(&full)
            {
                index
                    .files_by_name_tail
                    .entry(tail.to_string())
                    .or_default()
                    .push((file.clone(), full));
            }
            if file.file_name().and_then(|name| name.to_str()) == Some("__init__.py")
                && let Some(full) = owner_module_paths(file).into_iter().next()
            {
                index.init_files.entry(full).or_default().push(file.clone());
            }
            let Some(root) = index.project_root(file, &mut is_present) else {
                continue;
            };
            if !index.installable_roots.contains(&root)
                && INSTALLABLE_PROJECT_MARKERS
                    .iter()
                    .any(|marker| is_present(&root.join(marker)))
            {
                index.installable_roots.insert(root.clone());
            }
            let names = index.module_names_in(file, &root, &mut is_present);
            for module in &names {
                index
                    .files_by_module
                    .entry(module.clone())
                    .or_default()
                    .push((file.clone(), root.clone()));
                index
                    .files_by_any_name
                    .entry(module.clone())
                    .or_default()
                    .insert(normalized.clone());
            }
            index.names_by_file.insert(normalized, (root, names));
        }
        index
    }

    /// Every project-relative name of `file` (empty outside a nested
    /// project). Ungated: a caller asking which module a name may stand for
    /// reads more names here, never fewer, so it fails closed.
    pub(in crate::analysis::language::python) fn project_names_of(&self, file: &Path) -> &[String] {
        self.names_by_file
            .get(&normalized_path(file))
            .map_or(&[], |(_, names)| names.as_slice())
    }

    /// The nested project root of `file`, when it has one.
    pub(in crate::analysis::language::python) fn project_root_of(
        &self,
        file: &Path,
    ) -> Option<&Path> {
        self.names_by_file
            .get(&normalized_path(file))
            .map(|(root, _)| root.as_path())
    }

    /// The project-relative names under which a package initializer of the
    /// nested project `exporter_root` may import `file` with an absolute import
    /// (`from pkg.core import limit` in `svc/b/pkg/__init__.py`, #13737).
    /// From another project, or from outside every nested one (`None`), only
    /// the names `file` is installed under count (#22752). No other source file
    /// may yield the name under any repository- or project-relative path (a repo-root
    /// `pkg/core.py` or another project's `pkg/core.py`): which one an import
    /// loads then depends on `sys.path`, so the name identifies neither.
    pub(in crate::analysis::language::python) fn absolute_import_names(
        &self,
        file: &Path,
        exporter_root: Option<&Path>,
    ) -> Vec<String> {
        let file_key = normalized_path(file);
        let Some((file_root, names)) = self.names_by_file.get(&file_key) else {
            return Vec::new();
        };
        let same_project = exporter_root == Some(file_root.as_path());
        names
            .iter()
            .filter(|name| {
                self.files_by_any_name
                    .get(name.as_str())
                    .is_some_and(|files| files.iter().all(|other| *other == file_key))
                    && self.parents_are_own_packages(name, &file_key)
                    && (same_project || self.installed_package_name(file, name, file_root, &[]))
            })
            .cloned()
            .collect()
    }

    /// Whether every parent of the dotted `name` (`pkg` for `pkg.core`) is
    /// yielded only by a package `__init__.py` of a directory holding
    /// `file_key`, or by nothing (a namespace package). A plain module
    /// (`svc/a/pkg.py` beside `svc/a/pkg/core.py`) or another directory's
    /// package of that name is what `import pkg` loads instead, and then
    /// `pkg.core` is not the owner's module.
    fn parents_are_own_packages(&self, name: &str, file_key: &str) -> bool {
        let mut parent = name;
        while let Some((prefix, _)) = parent.rsplit_once('.') {
            parent = prefix;
            let own_package = |other: &String| {
                other
                    .strip_suffix("__init__.py")
                    .is_some_and(|dir| dir.ends_with('/') && file_key.starts_with(dir))
            };
            if self
                .files_by_any_name
                .get(parent)
                .is_some_and(|files| !files.iter().all(own_package))
            {
                return false;
            }
        }
        true
    }

    fn project_root(
        &mut self,
        file: &Path,
        is_present: &mut impl FnMut(&Path) -> bool,
    ) -> Option<PathBuf> {
        let cache = &mut self.marker_cache;
        nearest_project_root(file, &mut |dir: &Path| {
            *cache.entry(dir.to_path_buf()).or_insert_with(|| {
                PYTHON_PROJECT_MARKERS
                    .iter()
                    .any(|marker| is_present(&dir.join(marker)))
            })
        })
        .or_else(|| {
            let cache = &mut self.run_directory_cache;
            nearest_project_root(file, &mut |dir: &Path| {
                *cache.entry(dir.to_path_buf()).or_insert_with(|| {
                    RUN_DIRECTORY_MARKERS
                        .iter()
                        .any(|marker| is_present(&dir.join(marker)))
                        || is_present(&dir.join("conftest.py"))
                            && !is_present(&dir.join("__init__.py"))
                })
            })
        })
        .or_else(|| {
            // Below a source folder the repository root is the project, with
            // or without a project file there (`pants.toml`, `CMakeLists.txt`).
            let root = PathBuf::new();
            self.source_folder(file, &root, is_present).map(|_| root)
        })
    }

    /// The folder below the project `root` that holds the outermost package of
    /// `file` (#23645): `python` for `python/pkg/m.py` when `python/` has no
    /// `__init__.py`. Build tools install the package from there (maturin's
    /// `python-source`, setuptools' `package-dir`), so its tests import
    /// `pkg.m`. `None` for a file outside every package, and for the layouts
    /// [`owner_module_paths`] names itself (`src`, and `lib` at the root).
    fn source_folder(
        &mut self,
        file: &Path,
        root: &Path,
        is_present: &mut impl FnMut(&Path) -> bool,
    ) -> Option<PathBuf> {
        let mut is_package = |dir: &Path| {
            *self
                .package_cache
                .entry(dir.to_path_buf())
                .or_insert_with(|| is_present(&dir.join("__init__.py")))
        };
        let mut folder = file.parent().filter(|dir| is_package(dir))?;
        while is_package(folder) {
            folder = folder.parent()?;
        }
        let known =
            folder.file_name().is_some_and(|name| name == "src") || folder == Path::new("lib");
        (folder != root && folder.starts_with(root) && !known).then(|| folder.to_path_buf())
    }

    /// Every name `file` has in its project `root`: the project-relative ones,
    /// and those below its source folder and the folders above that one, any
    /// of which may be the import root of a namespace package
    /// (`python/acme/a/m.py` without `acme/__init__.py` is `acme.a.m`).
    fn module_names_in(
        &mut self,
        file: &Path,
        root: &Path,
        is_present: &mut impl FnMut(&Path) -> bool,
    ) -> Vec<String> {
        let mut names = project_relative_module_names(file, root);
        if let Some(folder) = self.source_folder(file, root, is_present) {
            for folder in folder.ancestors().take_while(|folder| *folder != root) {
                if let Some(name) = source_folder_module_name(file, folder)
                    && !names.contains(&name)
                {
                    names.push(name);
                }
            }
        }
        names
    }

    /// Whether `module` is the name of `file` below its source folder, and
    /// another file has it from the project or repository root (`pkg/m.py`
    /// beside `python/pkg/m.py`). Which one an import loads then depends on
    /// `sys.path`.
    fn is_shadowed_source_folder_name(&self, file: &Path, module: &str, root: &Path) -> bool {
        !project_relative_module_names(file, root)
            .iter()
            .any(|name| name == module)
            && self.files_by_repo_name.get(module).is_some_and(|files| {
                files
                    .iter()
                    .any(|other| normalized_path(other) != normalized_path(file))
            })
    }

    /// Whether `file` is the `__init__.py` of the package `name`, and nothing
    /// outside that package's directory has the name (#22751): a module file
    /// or a package of the name anywhere may be the one an import loads. A
    /// `tests` package is not what a project installs.
    fn is_only_package_named(&self, file: &Path, name: &str) -> bool {
        file.file_name().is_some_and(|last| last == "__init__.py")
            && !matches!(name, "src" | "test" | "tests")
            && file.parent().is_some_and(|package| {
                self.files_by_last_name
                    .get(name)
                    .is_none_or(|files| files.iter().all(|other| other.starts_with(package)))
            })
    }

    /// Whether `module`, a project-relative name of `file` in the project
    /// `root`, is an installed package name a test of any project imports the
    /// owner by (#17534): a dotted name (`liba.mathx`, never a bare `core`)
    /// of an installable project, or the name of a package directory at its
    /// root (`liba`, [`Self::is_only_package_named`]), that no other workspace
    /// file produces under any root. A test in another project that imports it loads this file
    /// once the owner's project is installed; nothing else answers to it. A
    /// name of the standard library (`time`, `email.utils`) is Python's own
    /// module there, so it never counts.
    ///
    /// "Any root" includes a directory only a test run puts on `sys.path`
    /// (#17879): a pytest `pythonpath` entry, a `conftest.py` that inserts a
    /// vendor directory, or `PYTHONPATH`. Such a directory is named in
    /// configuration or computed at run time, so every other file whose
    /// path ends with the name (`svc/b/lib/liba/mathx.py`) counts as a file
    /// that may answer to it, wherever it sits.
    fn installed_package_name(
        &self,
        file: &Path,
        module: &str,
        root: &Path,
        rival_roots: &[PathBuf],
    ) -> bool {
        if !rival_roots.is_empty()
            || module_value::names_stdlib_module(module)
            || !(module.contains('.') || self.is_only_package_named(file, module))
        {
            return false;
        }
        let file = normalized_path(file);
        let unique = self
            .files_by_repo_name
            .get(module)
            .is_none_or(|files| files.iter().all(|other| normalized_path(other) == file));
        let dotted_tail = format!(".{module}");
        let no_file_ends_with_name = name_tail(module)
            .and_then(|tail| self.files_by_name_tail.get(tail))
            .is_none_or(|files| {
                files.iter().all(|(other, full)| {
                    normalized_path(other) == file
                        || !(full == module || full.ends_with(&dotted_tail))
                })
            });
        unique && no_file_ends_with_name && self.installable_roots.contains(root)
    }
}

/// The last two segments of a dotted name, or `None` for a bare name.
fn name_tail(dotted: &str) -> Option<&str> {
    let last = dotted.rfind('.')?;
    let start = dotted[..last].rfind('.').map_or(0, |dot| dot + 1);
    dotted.get(start..)
}

/// Applies project-relative names to `owners` from a prebuilt index.
pub(in crate::analysis::language::python) fn apply_project_module_names_with(
    owners: &mut [PythonOwner],
    index: &mut ProjectNameIndex,
    mut is_present: impl FnMut(&Path) -> bool,
) {
    for owner in owners.iter_mut() {
        let Some(owner_root) = index.project_root(&owner.file, &mut is_present) else {
            continue;
        };
        let owner_file = normalized_path(&owner.file);
        let known = owner_module_paths(&owner.file);
        for module in index.module_names_in(&owner.file, &owner_root, &mut is_present) {
            if known.contains(&module)
                || index.is_shadowed_source_folder_name(&owner.file, &module, &owner_root)
                || owner
                    .ambiguous_src_modules
                    .iter()
                    .any(|ambiguous| ambiguous.module == module)
            {
                continue;
            }
            let rival_roots = rival_roots_for(&index.files_by_module, &module, |file, _| {
                normalized_path(file) == owner_file
            });
            // Another file of the same project yields the same name
            // (`pkg.py` beside `pkg/__init__.py`): the name alone does not say
            // which one an import loads, so it identifies neither (#13698).
            if rival_roots.contains(&owner_root) {
                continue;
            }
            let installed_package =
                index.installed_package_name(&owner.file, &module, &owner_root, &rival_roots);
            owner.ambiguous_src_modules.push(AmbiguousSrcModule {
                module,
                owner_root: owner_root.clone(),
                rival_roots,
                shadowed: false,
                installed_package,
            });
        }
        record_project_reexport_names(owner, index, &mut is_present, false);
        // A method's class exporters get the same project-relative names
        // under the same gate (#15967).
        record_project_reexport_names(owner, index, &mut is_present, true);
    }
}

/// Gives the package that re-exports `owner` its project-relative name
/// (`svc/b/pkg/__init__.py` in the project `svc/b` imports as `pkg`), so
/// `from pkg import limit` in a test of that project resolves (#13737).
/// [`apply_package_reexports`](super::super::reexports) only knows the
/// repository-relative paths (`svc.b.pkg`). The same closed gate applies as for
/// the owner's own names: the name goes through the ambiguity record under the
/// package's own project root (so only a test under that root may use it, or any
/// test when it is an installed name) and a same-project twin (`pkg.py` beside `pkg/__init__.py`) leaves
/// the name identifying neither. Runs after the reexport pass. With
/// `class_exporters` it names the packages that re-export a method's class.
fn record_project_reexport_names(
    owner: &mut PythonOwner,
    index: &mut ProjectNameIndex,
    is_present: &mut impl FnMut(&Path) -> bool,
    class_exporters: bool,
) {
    let modules_of = |owner: &PythonOwner| -> Vec<String> {
        if class_exporters {
            owner.class_reexport_modules.clone()
        } else {
            owner.reexport_modules.clone()
        }
    };
    let exporters = modules_of(owner)
        .iter()
        .filter_map(|module| index.init_files.get(module))
        .flatten()
        .cloned()
        .collect::<Vec<_>>();
    for init in exporters {
        // A package of no nested project has no project-relative name. One of
        // another project (#22752) has it for the tests of that project.
        let Some(init_root) = index.project_root(&init, is_present) else {
            continue;
        };
        let known = owner_module_paths(&init);
        for module in index.module_names_in(&init, &init_root, is_present) {
            if known.contains(&module)
                || index.is_shadowed_source_folder_name(&init, &module, &init_root)
                || modules_of(owner).contains(&module)
                || owner
                    .ambiguous_src_modules
                    .iter()
                    .any(|ambiguous| ambiguous.module == module)
            {
                continue;
            }
            let init_file = normalized_path(&init);
            let rival_roots = rival_roots_for(&index.files_by_module, &module, |file, _| {
                normalized_path(file) == init_file
            });
            if rival_roots.contains(&init_root) {
                continue;
            }
            let installed_package =
                index.installed_package_name(&init, &module, &init_root, &rival_roots);
            owner.ambiguous_src_modules.push(AmbiguousSrcModule {
                module: module.clone(),
                owner_root: init_root.clone(),
                rival_roots,
                shadowed: false,
                installed_package,
            });
            if class_exporters {
                owner.class_reexport_modules.push(module);
            } else {
                owner.reexport_modules.push(module);
            }
        }
    }
}

/// Every dotted module path under which `test_file` may import the owner: its
/// repository-relative paths plus the project-relative names recorded by
/// [`apply_project_module_names`] whose project root holds `test_file`.
/// Project-relative names are short (`core`, `pkg.main`), so they are only
/// ever offered with that root check and are never used for suffix or package
/// prefix matching elsewhere.
pub(in crate::analysis::language::python) fn owner_import_modules_for(
    owner: &PythonOwner,
    test_file: &Path,
) -> Vec<String> {
    let mut paths = owner_module_paths(&owner.file);
    for ambiguous in &owner.ambiguous_src_modules {
        if !paths.contains(&ambiguous.module)
            && !owner.reexport_modules.contains(&ambiguous.module)
            && module_name_identifies_owner_for(owner, &ambiguous.module, test_file)
        {
            paths.push(ambiguous.module.clone());
        }
    }
    paths
}

/// The dotted module paths under which `test_file` may import the module that
/// *defines* the owner: [`owner_import_modules_for`] without the packages that
/// only re-export the owner's class (#15967). Those carry a project-relative
/// name in the ambiguity record too, but `pkg.LIMIT` or `patch("pkg.time.time")`
/// through such a package reads the initializer's own namespace, not the
/// defining module's (#14035).
pub(in crate::analysis::language::python) fn owner_defining_modules_for(
    owner: &PythonOwner,
    test_file: &Path,
) -> Vec<String> {
    let mut paths = owner_import_modules_for(owner, test_file);
    paths.retain(|path| !owner.class_reexport_modules.contains(path));
    paths
}

/// Whether a test's `from M import <owner name>` loads a same-named function
/// of a rival project rather than the owner (#17534): `M` is a name the owner
/// shares with other projects (`common.util` in `libs/a` and `libs/b`), the
/// test sits in a rival project where `M` does not identify the owner, and
/// that rival's own `M` defines a function of the owner's name. This is the
/// affirmative evidence `bare_name_bound_to_other_module` needs; a rival that
/// does not define the name, or a shadowed name, proves nothing.
pub(super) fn project_name_binds_rival_definition(
    owner: &PythonOwner,
    module: &str,
    test_file: &Path,
) -> bool {
    let Some(ambiguous) = owner
        .ambiguous_src_modules
        .iter()
        .find(|ambiguous| ambiguous.module == module)
    else {
        return false;
    };
    if ambiguous.shadowed || module_name_identifies_owner_for(owner, module, test_file) {
        return false;
    }
    ambiguous.rival_roots.iter().any(|root| {
        if !path_is_under(test_file, root) {
            return false;
        }
        let dotted = normalized_path(root).replace('/', ".");
        let prefix = if dotted.is_empty() {
            String::new()
        } else {
            format!("{dotted}.")
        };
        let flat = format!("{prefix}{module}");
        let src = format!("{prefix}src.{module}");
        owner
            .rival_definition_modules
            .iter()
            .any(|rival| rival == flat || rival == src)
    })
}

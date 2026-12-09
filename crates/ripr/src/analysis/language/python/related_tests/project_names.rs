//! Project-relative module names of owners inside nested Python projects
//! (#13675).
//!
//! In a monorepo where each package is its own project (`svc/b/pyproject.toml`)
//! a test imports `svc/b/core.py` as `core`. These names go through the #4566
//! ambiguity record, so a name identifies the owner only for a test under the
//! owner's project root.

use super::super::source_utils::normalized_path;
use super::{
    AmbiguousSrcModule, PythonOwner, module_name_identifies_owner_for, owner_module_paths,
    path_is_under, rival_roots_for,
};
use std::collections::BTreeMap;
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

/// The project markers of an installable project, whose packages a sibling
/// project installs and imports by their package names (#17534). `pytest.ini`
/// and `tox.ini` only configure a test run.
const INSTALLABLE_PROJECT_MARKERS: [&str; 3] = ["pyproject.toml", "setup.py", "setup.cfg"];

/// The deepest non-root ancestor directory of `file` that holds a project
/// marker. The repository root is excluded: its project-relative names are the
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

/// Records each owner's project-relative module names (`svc/b/core.py` in the
/// project `svc/b` imports as `core`) so a test inside that project resolves
/// `from core import limit`. A project-relative name identifies the owner only
/// for a test under the owner's project root, which also keeps a same-named
/// module of a sibling project from crediting this one. Runs after
/// [`apply_src_module_ambiguity`]; names already recorded there keep their
/// meaning.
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
    files_by_module: BTreeMap<String, Vec<(PathBuf, PathBuf)>>,
    /// Package initializers by their repository-relative module path, to find
    /// the file behind each recorded re-exporting package.
    init_files: BTreeMap<String, Vec<PathBuf>>,
    /// Every file by each dotted name [`owner_module_paths`] gives it, so a
    /// project-relative name another file also answers to is never taken as
    /// an installed package name.
    files_by_repo_name: BTreeMap<String, Vec<PathBuf>>,
    /// Every file by the last two segments of its repository-relative dotted
    /// path, to find a file whose path ends with an installed package name
    /// under a directory [`owner_module_paths`] does not treat as an import
    /// root (#17879).
    files_by_name_tail: BTreeMap<String, Vec<(PathBuf, String)>>,
    installable_cache: BTreeMap<PathBuf, bool>,
}

impl ProjectNameIndex {
    pub(in crate::analysis::language::python) fn build<'a>(
        source_files: impl Iterator<Item = &'a PathBuf>,
        mut is_present: impl FnMut(&Path) -> bool,
    ) -> Self {
        let mut index = Self {
            marker_cache: BTreeMap::new(),
            files_by_module: BTreeMap::new(),
            init_files: BTreeMap::new(),
            files_by_repo_name: BTreeMap::new(),
            files_by_name_tail: BTreeMap::new(),
            installable_cache: BTreeMap::new(),
        };
        for file in source_files {
            for name in owner_module_paths(file) {
                index
                    .files_by_repo_name
                    .entry(name)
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
            for module in project_relative_module_names(file, &root) {
                index
                    .files_by_module
                    .entry(module)
                    .or_default()
                    .push((file.clone(), root.clone()));
            }
        }
        index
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
    }

    /// Whether `module`, a project-relative name of `file` in the project
    /// `root`, is an installed package name a test of any project imports the
    /// owner by (#17534): a dotted name (`liba.mathx`, never a bare `core`)
    /// of an installable project, that no other workspace file produces under
    /// any root. A test in another project that imports it loads this file
    /// once the owner's project is installed; nothing else answers to it.
    ///
    /// "Any root" includes a directory only a test run puts on `sys.path`
    /// (#17879): a pytest `pythonpath` entry, a `conftest.py` that inserts a
    /// vendor directory, or `PYTHONPATH`. Such a directory is named in
    /// configuration or computed at run time, so every other file whose
    /// path ends with the name (`svc/b/lib/liba/mathx.py`) counts as a file
    /// that may answer to it, wherever it sits.
    fn installed_package_name(
        &mut self,
        file: &Path,
        module: &str,
        root: &Path,
        rival_roots: &[PathBuf],
        is_present: &mut impl FnMut(&Path) -> bool,
    ) -> bool {
        if !rival_roots.is_empty() || !module.contains('.') {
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
        unique
            && no_file_ends_with_name
            && *self
                .installable_cache
                .entry(root.to_path_buf())
                .or_insert_with(|| {
                    INSTALLABLE_PROJECT_MARKERS
                        .iter()
                        .any(|marker| is_present(&root.join(marker)))
                })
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
        for module in project_relative_module_names(&owner.file, &owner_root) {
            if known.contains(&module)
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
            let installed_package = index.installed_package_name(
                &owner.file,
                &module,
                &owner_root,
                &rival_roots,
                &mut is_present,
            );
            owner.ambiguous_src_modules.push(AmbiguousSrcModule {
                module,
                owner_root: owner_root.clone(),
                rival_roots,
                shadowed: false,
                installed_package,
            });
        }
        record_project_reexport_names(owner, &owner_root, index, &mut is_present, false);
        // A method's class exporters get the same project-relative names
        // under the same gate (#15967).
        record_project_reexport_names(owner, &owner_root, index, &mut is_present, true);
    }
}

/// Gives the package that re-exports `owner` its project-relative name
/// (`svc/b/pkg/__init__.py` in the project `svc/b` imports as `pkg`), so
/// `from pkg import limit` in a test of that project resolves (#13737).
/// [`apply_package_reexports`](super::super::reexports) only knows the
/// repository-relative paths (`svc.b.pkg`). The same closed gate applies as for
/// the owner's own names: the package must sit in the owner's project root, the
/// name goes through the ambiguity record (so only a test under that root may
/// use it) and a same-project twin (`pkg.py` beside `pkg/__init__.py`) leaves
/// the name identifying neither. Runs after the reexport pass. With
/// `class_exporters` it names the packages that re-export a method's class.
fn record_project_reexport_names(
    owner: &mut PythonOwner,
    owner_root: &Path,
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
        // A package of another project (or of none) is not importable by a
        // project-relative name from this owner's project.
        if index.project_root(&init, is_present).as_deref() != Some(owner_root) {
            continue;
        }
        let known = owner_module_paths(&init);
        for module in project_relative_module_names(&init, owner_root) {
            if known.contains(&module)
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
            if rival_roots.iter().any(|root| root == owner_root) {
                continue;
            }
            let installed_package =
                index.installed_package_name(&init, &module, owner_root, &rival_roots, is_present);
            owner.ambiguous_src_modules.push(AmbiguousSrcModule {
                module: module.clone(),
                owner_root: owner_root.to_path_buf(),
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
            .any(|rival| *rival == flat || *rival == src)
    })
}

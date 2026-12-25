//! Test-local modules that shadow an owner's module name (#13706).
//!
//! Under pytest's default prepend import mode the directory of a test file
//! (and, while a directory is a package, each parent up to the first
//! directory that is not, plus the basedir of every collected `conftest.py`
//! and the repository root) is on `sys.path` ahead of any project root. A
//! helper module there (`svc/a/tests/core.py`) therefore answers
//! `from core import limit` in `svc/a/tests/test_x.py` instead of the project
//! module `svc/a/core.py`. Rival modules are otherwise collected only from
//! non-test files, so this records the modules that precede on a test's path.

use super::super::source_utils::is_test_file;
use super::project_names::PYTHON_PROJECT_MARKERS;
use super::{PythonOwner, owner_module_paths};
use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::path::{Path, PathBuf};

/// A top-level module name of an owner that another workspace module of the
/// same name shadows for the tests in `test_dirs`.
#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub(in crate::analysis::language::python) struct TestLocalShadow {
    /// The shadowed top-level module name (`core`).
    module: String,
    /// Directories of test files whose `sys.path` holds the shadowing module's
    /// directory ahead of any project root.
    test_dirs: Vec<PathBuf>,
}

/// The directories pytest's prepend import mode puts on `sys.path` for a test
/// in `dir`:
/// - the basedir of the test directory: the first directory at or above it
///   without an `__init__.py`; package directories themselves are never
///   inserted, so they are not included;
/// - the same basedir for every directory at or above the test that holds a
///   `conftest.py`, since a collected conftest inserts its basedir into the
///   process-wide `sys.path` too;
/// - the same basedir for every directory above the test, up to and including
///   the test's nearest project root (a directory with a project marker such
///   as `pyproject.toml`), that holds a file pytest collects by default
///   (`test_*.py`, `*_test.py`): a run that collects that directory imports
///   the module and inserts its basedir into the process-wide `sys.path`
///   (#14083 A5). Collection order, a run of the subdirectory alone and sibling
///   directories collected in the same run are not modelled, and test modules
///   above the project root belong to another project's run;
/// - the repository root (a root conftest, `python -m pytest` or an editable
///   install reach it).
fn prepend_path_dirs(
    dir: &Path,
    files: &BTreeSet<&Path>,
    collected_dirs: &BTreeSet<PathBuf>,
) -> Vec<PathBuf> {
    let basedir = |start: &Path| {
        let mut current = start.to_path_buf();
        while !current.as_os_str().is_empty()
            && files.contains(current.join("__init__.py").as_path())
        {
            current = current.parent().unwrap_or(Path::new("")).to_path_buf();
        }
        current
    };
    let mut dirs = vec![basedir(dir)];
    let mut ancestor = dir.to_path_buf();
    // Collected modules count only inside the test's own project; the
    // repository root's modules count only when no nearer project root exists.
    let mut within_project = true;
    loop {
        let collected_here =
            within_project && ancestor != dir && collected_dirs.contains(&ancestor);
        if files.contains(ancestor.join("conftest.py").as_path()) || collected_here {
            let base = basedir(&ancestor);
            if !dirs.contains(&base) {
                dirs.push(base);
            }
        }
        if ancestor.as_os_str().is_empty() {
            break;
        }
        if PYTHON_PROJECT_MARKERS
            .iter()
            .any(|marker| files.contains(ancestor.join(marker).as_path()))
        {
            within_project = false;
        }
        ancestor = ancestor.parent().unwrap_or(Path::new("")).to_path_buf();
    }
    if !dirs.iter().any(|dir| dir.as_os_str().is_empty()) {
        dirs.push(PathBuf::new());
    }
    dirs
}

/// Whether pytest's default `python_files` (`test_*.py`, `*_test.py`)
/// collects `file`. Narrower than [`is_test_file`], which also counts helper
/// modules under a `tests` directory that pytest never imports on its own.
fn is_default_collected_module(file: &Path) -> bool {
    file.file_name()
        .and_then(|name| name.to_str())
        .and_then(|name| name.strip_suffix(".py"))
        .is_some_and(|stem| stem.starts_with("test_") || stem.ends_with("_test"))
}

/// The top-level module a workspace `.py` file defines and the directory that
/// holds it: `D/name.py` is `name` in `D`; `D/name/__init__.py` is the
/// package `name` in `D`. Any file qualifies, not only test-flagged ones
/// (`svc/a/e2e/core.py` beside `svc/a/e2e/test_x.py`): whether it precedes the
/// project root is decided by the test's `sys.path`, not by its own name.
fn local_module(file: &Path) -> Option<(String, PathBuf)> {
    if file.extension()?.to_str()? != "py" {
        return None;
    }
    let stem = file.file_stem()?.to_str()?;
    let parent = file.parent().unwrap_or(Path::new(""));
    if stem == "__init__" {
        let name = parent.file_name()?.to_str()?;
        let grandparent = parent.parent().unwrap_or(Path::new(""));
        return Some((name.to_string(), grandparent.to_path_buf()));
    }
    Some((stem.to_string(), parent.to_path_buf()))
}

/// Whether `file` is the owner's own module or a package `__init__.py` above
/// it: those are the owner's module, not a rival that shadows it.
fn is_owners_own_module(file: &Path, owner_file: &Path) -> bool {
    file == owner_file
        || (file.file_name().and_then(|name| name.to_str()) == Some("__init__.py")
            && file.parent().is_some_and(|dir| owner_file.starts_with(dir)))
}

/// Records on each owner the top-level names of its module paths that another
/// workspace module of the same name shadows for some tests, with the test
/// directories affected. `files` is every discovered workspace file, test
/// files included.
pub(in crate::analysis::language::python) fn apply_test_local_shadows<'a>(
    owners: &mut [PythonOwner],
    files: impl Iterator<Item = &'a PathBuf>,
) {
    let index = TestLocalShadowIndex::build(files);
    index.apply(owners);
}

/// The workspace-wide lookups [`TestLocalShadowIndex::apply`] reads, built once
/// so a caller applying shadows slice by slice (repo scans load one production
/// file at a time) does not rebuild them per slice.
pub(in crate::analysis::language::python) struct TestLocalShadowIndex {
    locals_by_name: BTreeMap<String, Vec<(PathBuf, PathBuf)>>,
    path_dirs_by_test_dir: BTreeMap<PathBuf, Vec<PathBuf>>,
}

impl TestLocalShadowIndex {
    pub(in crate::analysis::language::python) fn build<'a>(
        files: impl Iterator<Item = &'a PathBuf>,
    ) -> Self {
        let files = files.map(PathBuf::as_path).collect::<BTreeSet<_>>();
        let mut locals_by_name: BTreeMap<String, Vec<(PathBuf, PathBuf)>> = BTreeMap::new();
        let mut test_dirs: BTreeSet<PathBuf> = BTreeSet::new();
        let mut collected_dirs: BTreeSet<PathBuf> = BTreeSet::new();
        for file in &files {
            if is_test_file(file) {
                test_dirs.insert(file.parent().unwrap_or(Path::new("")).to_path_buf());
            }
            if is_default_collected_module(file) {
                collected_dirs.insert(file.parent().unwrap_or(Path::new("")).to_path_buf());
            }
            if let Some((name, dir)) = local_module(file) {
                locals_by_name
                    .entry(name)
                    .or_default()
                    .push((dir, file.to_path_buf()));
            }
        }
        let path_dirs_by_test_dir = if locals_by_name.is_empty() {
            BTreeMap::new()
        } else {
            test_dirs
                .iter()
                .map(|dir| (dir.clone(), prepend_path_dirs(dir, &files, &collected_dirs)))
                .collect()
        };
        Self {
            locals_by_name,
            path_dirs_by_test_dir,
        }
    }

    /// The test directories whose `sys.path` holds a module of `locals` that is
    /// not the owner's own.
    fn affected_test_dirs(&self, locals: &[(PathBuf, PathBuf)], owner_file: &Path) -> Vec<PathBuf> {
        let local_dirs = locals
            .iter()
            .filter(|(_, file)| !is_owners_own_module(file, owner_file))
            .map(|(dir, _)| dir)
            .collect::<BTreeSet<_>>();
        self.path_dirs_by_test_dir
            .iter()
            .filter(|(_, path_dirs)| path_dirs.iter().any(|dir| local_dirs.contains(dir)))
            .map(|(test_dir, _)| test_dir.clone())
            .collect()
    }

    /// Sets `test_local_shadows` on every owner of the slice.
    pub(in crate::analysis::language::python) fn apply(&self, owners: &mut [PythonOwner]) {
        if self.locals_by_name.is_empty() || self.path_dirs_by_test_dir.is_empty() {
            return;
        }
        // The answer for a name depends only on the owner's file, and the
        // owners of a file name mostly the same modules.
        let mut memo: HashMap<(PathBuf, String), Vec<PathBuf>> = HashMap::new();
        for owner in owners.iter_mut() {
            let mut names = BTreeSet::new();
            let modules = owner_module_paths(&owner.file)
                .into_iter()
                .chain(owner.reexport_modules.iter().cloned())
                .chain(
                    owner
                        .ambiguous_src_modules
                        .iter()
                        .map(|ambiguous| ambiguous.module.clone()),
                )
                // The modules the owner imports from: a test-local package of
                // the same root answers a test's identical import too (#15356).
                .chain(
                    owner
                        .imports
                        .iter()
                        .map(|import| import.source_module.clone()),
                );
            for module in modules {
                if let Some(root) = module.split('.').next().filter(|root| !root.is_empty()) {
                    names.insert(root.to_string());
                }
            }
            owner.test_local_shadows = names
                .into_iter()
                .filter_map(|module| {
                    let locals = self.locals_by_name.get(&module)?;
                    let affected = memo
                        .entry((owner.file.clone(), module.clone()))
                        .or_insert_with(|| self.affected_test_dirs(locals, &owner.file));
                    (!affected.is_empty()).then_some(TestLocalShadow {
                        module,
                        test_dirs: affected.clone(),
                    })
                })
                .collect();
        }
    }
}

/// Whether a workspace module shadows the top-level name of `module` for
/// `test_file`, so the bare import names that module and not the owner.
pub(super) fn test_local_module_shadows(
    owner: &PythonOwner,
    module: &str,
    test_file: &Path,
) -> bool {
    let Some(root) = module.split('.').next() else {
        return false;
    };
    let test_dir = test_file.parent().unwrap_or(Path::new(""));
    owner
        .test_local_shadows
        .iter()
        .any(|shadow| shadow.module == root && shadow.test_dirs.iter().any(|dir| dir == test_dir))
}

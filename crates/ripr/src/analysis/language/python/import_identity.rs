//! Positive import custody for the bounded Python readings (#12952).
//!
//! Legacy module-value passes keep their stricter configured-path refusal.
//! This owner admits one additional root only when its source and every
//! competing spelling of the changed module can be checked physically.

use super::module_value::{self, ForeignWrites};
use super::related_tests::owner_module_paths;
use super::source_facts::parse_module_result;
use crate::analysis::committed_source::{
    EntryKind, committed_bytes_at, committed_text_at, entry_kind_at, is_file_at, read_dir_at,
};
use crate::analysis::disk_spelling::entry_kind_exactly;
use rustpython_parser::ast::{self, Expr, Mod, Stmt};
use std::collections::{BTreeSet, HashMap};
use std::path::{Component, Path, PathBuf};

const CONFIG_NAMES: [&str; 7] = [
    "pytest.ini",
    ".pytest.ini",
    "pytest.toml",
    ".pytest.toml",
    "pyproject.toml",
    "setup.cfg",
    "tox.ini",
];
const MAX_CONFIG_BYTES: u64 = 64 * 1024;
const MAX_DIRECTORY_ENTRIES: usize = 4096;

#[derive(Default)]
struct ImportCustodyCaches {
    source_initializers: HashMap<PathBuf, Option<bool>>,
    owner_inert_initializers: std::collections::HashSet<PathBuf>,
}

// Directory listings read on this thread, so a test can pin one scan per owner
// package directory rather than one per import root (#20760).
#[cfg(test)]
thread_local! {
    pub(crate) static SOURCE_INITIALIZER_SCANS: std::cell::Cell<usize> =
        const { std::cell::Cell::new(0) };
}

#[cfg(test)]
thread_local! {
    pub(crate) static INERT_INITIALIZER_CHECKS: std::cell::Cell<usize> =
        const { std::cell::Cell::new(0) };
}

#[cfg(test)]
pub(crate) fn reset_source_initializer_scan_count() {
    SOURCE_INITIALIZER_SCANS.with(|count| count.set(0));
    INERT_INITIALIZER_CHECKS.with(|count| count.set(0));
}

#[cfg(test)]
pub(crate) fn source_initializer_scan_count() -> usize {
    SOURCE_INITIALIZER_SCANS.with(|count| count.get())
}

#[cfg(test)]
pub(crate) fn inert_initializer_check_count() -> usize {
    INERT_INITIALIZER_CHECKS.with(|count| count.get())
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum ImportPathAdmission {
    Existing,
    CanonicalSrc,
    Refused,
}

impl ImportPathAdmission {
    pub(super) fn admitted(self) -> bool {
        self != Self::Refused
    }
}

/// Keep the established configuration parser as the default. Its sole
/// exception is the root pyproject's literal one-entry `src` setting, with
/// no other configuration file or unresolved import-path spelling.
pub(super) fn import_path_admission(
    root: &Path,
    roots: &BTreeSet<&Path>,
    strict_configured: bool,
) -> ImportPathAdmission {
    if !roots.contains(Path::new("")) || !regular_path(root, Path::new(""), false) {
        return ImportPathAdmission::Refused;
    }
    let mut configs = Vec::new();
    for directory in roots {
        if !regular_path(root, directory, false) {
            return ImportPathAdmission::Refused;
        }
        for name in CONFIG_NAMES {
            let path = directory.join(name);
            // Presence at the analysed commit, when that differs from the disk.
            match committed_bytes_at(&root.join(&path)) {
                Some(Ok(_)) => {
                    configs.push(path);
                    continue;
                }
                Some(Err(error)) if error.kind() == std::io::ErrorKind::NotFound => continue,
                Some(Err(_)) => return ImportPathAdmission::Refused,
                None => {}
            }
            match std::fs::symlink_metadata(root.join(&path)) {
                Ok(metadata) if metadata.file_type().is_file() => configs.push(path),
                Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
                _ => return ImportPathAdmission::Refused,
            }
        }
    }
    if !strict_configured {
        return ImportPathAdmission::Existing;
    }
    if configs.as_slice() != [PathBuf::from("pyproject.toml")]
        || !roots.contains(Path::new("src"))
        || !regular_path(root, Path::new("src"), false)
    {
        return ImportPathAdmission::Refused;
    }
    match root_pyproject_text(root) {
        Some(text) if canonical_src_setting(&text) => ImportPathAdmission::CanonicalSrc,
        _ => ImportPathAdmission::Refused,
    }
}

/// The root `pyproject.toml` at the analysed snapshot, when it is UTF-8 and at
/// most [`MAX_CONFIG_BYTES`] long.
fn root_pyproject_text(root: &Path) -> Option<String> {
    let path = root.join("pyproject.toml");
    if let Some(committed) = committed_text_at(&path, MAX_CONFIG_BYTES) {
        return committed.ok();
    }
    crate::bounded_input::read_repository_artifact_with_limit(path, MAX_CONFIG_BYTES).ok()
}

fn canonical_src_setting(text: &str) -> bool {
    let lowered = text.to_ascii_lowercase();
    if lowered.contains("addopts")
        || lowered.contains("python_paths")
        || lowered.matches("pythonpath").count() != 1
    {
        return false;
    }
    let Ok(mut table) = text.parse::<toml::Table>() else {
        return false;
    };
    let Some(setting) = table
        .get_mut("tool")
        .and_then(|value| value.get_mut("pytest"))
        .and_then(|value| value.get_mut("ini_options"))
        .and_then(|value| value.get_mut("pythonpath"))
    else {
        return false;
    };
    if !matches!(setting, toml::Value::Array(entries)
        if matches!(entries.as_slice(), [toml::Value::String(entry)] if entry == "src"))
    {
        return false;
    }
    *setting = toml::Value::Array(vec![toml::Value::String(".".to_string())]);
    let Ok(remaining) = toml::to_string(&table) else {
        return false;
    };
    // Parsing exposes escaped keys and values before the same strict reader
    // checks the rest. A second path setting, including an own-directory
    // alias, is outside this one-root admission.
    let remaining_lowered = remaining.to_ascii_lowercase();
    remaining_lowered.matches("pythonpath").count() == 1
        && !remaining_lowered.contains("python_paths")
        && !module_value::sets_unread_import_path(true, &remaining)
}

/// Import roots and per-run filesystem memoization for shadow checks (#20760).
pub(super) struct ImportShadowRoots<'probe, 'roots> {
    pub probe: &'probe mut module_value::CompiledPackageShadowProbe,
    pub import_roots: &'roots BTreeSet<&'roots Path>,
    pub extension_names: Option<&'roots BTreeSet<String>>,
}

/// `foreign` is the raw per-file view, before the legacy configured-path
/// refusal marks its overloaded module-name bit. Never clear that bit on
/// the shared owner; only callers holding this positive fact may use it.
pub(super) fn module_import_unshadowed(
    root: &Path,
    file: &Path,
    sources: &HashMap<PathBuf, String>,
    shadow_roots: ImportShadowRoots<'_, '_>,
    admission: ImportPathAdmission,
    foreign: &ForeignWrites,
) -> bool {
    let mut custody_caches = ImportCustodyCaches::default();
    if !admission.admitted()
        || !sources.contains_key(file)
        || !module_file_components(file)
        || !regular_path(root, file, true)
        || foreign.shares_module_name()
        || module_value::extension_beside(root, file)
        || module_value::compiled_package_shadow(
            shadow_roots.probe,
            root,
            shadow_roots.import_roots,
            file,
        )
        || shadow_roots
            .extension_names
            .is_none_or(|names| module_value::shadowed_by_extension(names, file))
        || (admission == ImportPathAdmission::CanonicalSrc && !file.starts_with(Path::new("src")))
        || !own_package_chain(root, file, sources, &mut custody_caches)
    {
        return false;
    }
    // Every spelling accepted by the consumers must refer to this file.
    // This includes `src.fx.core` as well as the src-layout `fx.core`.
    owner_module_paths(file).iter().all(|module| {
        !module.is_empty()
            && !module_value::names_stdlib_module(module)
            && shadow_roots.import_roots.iter().all(|base| {
                regular_path(root, base, false)
                    && module_route_unshadowed(
                        root,
                        base,
                        module,
                        file,
                        sources,
                        &mut custody_caches,
                    )
            })
    })
}

/// A source, package or compiled module on any admitted import root can replace
/// the external module, including sources excluded from the workspace facts.
pub(super) fn external_module_unshadowed(
    root: &Path,
    import_roots: &BTreeSet<&Path>,
    extension_names: Option<&BTreeSet<String>>,
    module: &Path,
) -> bool {
    let mut probe = module_value::CompiledPackageShadowProbe::default();
    let shadow_roots = ImportShadowRoots {
        probe: &mut probe,
        import_roots,
        extension_names,
    };
    external_module_unshadowed_with(root, shadow_roots, module)
}

/// [`external_module_unshadowed`] with the run's own probe, for a caller that
/// asks about several modules.
pub(super) fn external_module_unshadowed_with(
    root: &Path,
    shadow_roots: ImportShadowRoots<'_, '_>,
    module: &Path,
) -> bool {
    shadow_roots.import_roots.contains(Path::new(""))
        && shadow_roots
            .extension_names
            .is_some_and(|names| !super::module_value::shadowed_by_extension(names, module))
        && !super::module_value::compiled_package_shadow(
            shadow_roots.probe,
            root,
            shadow_roots.import_roots,
            module,
        )
        && shadow_roots.import_roots.iter().all(|directory| {
            matches!(
                entry_kind_at(&root.join(directory).join(module)),
                Err(error) if error.kind() == std::io::ErrorKind::NotFound
            )
        })
}

fn module_identifier(name: &str) -> bool {
    let mut characters = name.chars();
    characters
        .next()
        .is_some_and(|ch| ch.is_alphabetic() || ch == '_')
        && characters.all(|ch| crate::analysis::is_name_letter(ch) || ch == '_')
}

fn module_file_components(file: &Path) -> bool {
    file.extension().is_some_and(|extension| extension == "py")
        && file
            .file_stem()
            .and_then(|stem| stem.to_str())
            .is_some_and(module_identifier)
        && file.parent().is_some_and(|parent| {
            parent.components().all(|component| match component {
                Component::Normal(name) => name.to_str().is_some_and(module_identifier),
                _ => false,
            })
        })
}

fn own_package_chain(
    root: &Path,
    file: &Path,
    sources: &HashMap<PathBuf, String>,
    caches: &mut ImportCustodyCaches,
) -> bool {
    let Some(parent) = file.parent() else {
        return false;
    };
    for directory in parent
        .ancestors()
        .take_while(|path| !path.as_os_str().is_empty())
    {
        let Some(initializer) =
            cached_source_initializer(root, directory, &mut caches.source_initializers)
        else {
            return false;
        };
        if !initializer {
            // A top-level src layout directory is an import root, not a
            // required package. All packages below it must be read and inert.
            if directory != Path::new("src") {
                return false;
            }
        } else {
            let init = directory.join("__init__.py");
            if init != file && !inert_initializer(root, &init, sources) {
                return false;
            }
            if init != file {
                caches.owner_inert_initializers.insert(init);
            }
        }
    }
    true
}

fn module_route_unshadowed(
    root: &Path,
    base: &Path,
    module: &str,
    own: &Path,
    sources: &HashMap<PathBuf, String>,
    caches: &mut ImportCustodyCaches,
) -> bool {
    let parts: Vec<&str> = module.split('.').collect();
    let mut directory = base.to_path_buf();
    for (index, part) in parts.iter().enumerate() {
        if !module_identifier(part) {
            return false;
        }
        directory.push(part);
        let source = directory.with_extension("py");
        // Python matches module names against the listing exactly on every
        // platform, so a `Foo.py` a case-insensitive host finds for `foo` is
        // no shadow (#16385). The owner's own path is spelled exactly
        // already and needs no listing.
        match own_or_exact_kind(root, &source, own) {
            Ok(EntryKind::File) if source == own && index + 1 == parts.len() => {}
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
            _ => return false,
        }
        match own_or_exact_kind(root, &directory, own) {
            Ok(EntryKind::Directory) => {}
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => return true,
            _ => return false,
        }
        let Some(initializer) =
            cached_source_initializer(root, &directory, &mut caches.source_initializers)
        else {
            return false;
        };
        if initializer {
            let init = directory.join("__init__.py");
            // Another package of that name on the route is found first.
            if !own.starts_with(&directory)
                || (init != own
                    && !caches.owner_inert_initializers.contains(&init)
                    && !inert_initializer(root, &init, sources))
            {
                return false;
            }
        }
    }
    true
}

fn cached_source_initializer(
    root: &Path,
    directory: &Path,
    cache: &mut HashMap<PathBuf, Option<bool>>,
) -> Option<bool> {
    if let Some(cached) = cache.get(directory) {
        return *cached;
    }
    let result = source_initializer(root, directory);
    cache.insert(directory.to_path_buf(), result);
    result
}

/// The kind of the root-relative `path`, read in Python's letter-case rules
/// unless `path` is `own` or one of its directories, whose spelling came
/// from the listing that found the file.
fn own_or_exact_kind(root: &Path, path: &Path, own: &Path) -> std::io::Result<EntryKind> {
    if own.starts_with(path) {
        entry_kind_at(&root.join(path))
    } else {
        entry_kind_exactly(&root.join(path))
    }
}

/// Absence is known only after enumerating the bounded physical directory.
/// Compiled, alternate-name, unreadable and ambiguous initializers refuse.
fn source_initializer(root: &Path, directory: &Path) -> Option<bool> {
    #[cfg(test)]
    SOURCE_INITIALIZER_SCANS.with(|count| count.set(count.get().saturating_add(1)));
    let mut source = false;
    for (count, entry) in read_dir_at(&root.join(directory)).ok()?.enumerate() {
        if count >= MAX_DIRECTORY_ENTRIES {
            return None;
        }
        let entry = entry.ok()?;
        let name = entry.file_name();
        let name = name.to_str()?;
        if name.split('.').next() == Some("__init__")
            && [".py", ".pyc", ".so", ".pyd"]
                .iter()
                .any(|suffix| name.ends_with(suffix))
        {
            if name != "__init__.py" || !entry.file_type().ok()?.is_file() || source {
                return None;
            }
            source = true;
        }
    }
    Some(source)
}

/// Pytest loads the containing packages and conftests before the assertion.
/// Even a bare import that re-exports no fixture can fail during collection.
pub(super) fn inert_test_directory(
    root: &Path,
    directory: &Path,
    sources: &HashMap<PathBuf, String>,
) -> bool {
    if !regular_path(root, directory, false) {
        return false;
    }
    let inert = |path: &Path| {
        sources
            .get(path)
            .is_some_and(|text| !module_value::names_may_differ(text))
            && inert_initializer(root, path, sources)
    };
    let conftest = directory.join("conftest.py");
    if is_file_at(&root.join(&conftest)) && !inert(&conftest) {
        return false;
    }
    match source_initializer(root, directory) {
        Some(false) => true,
        Some(true) => inert(&directory.join("__init__.py")),
        None => false,
    }
}

fn inert_initializer(root: &Path, file: &Path, sources: &HashMap<PathBuf, String>) -> bool {
    #[cfg(test)]
    INERT_INITIALIZER_CHECKS.with(|count| count.set(count.get().saturating_add(1)));
    let Some(source) = sources.get(file) else {
        return false;
    };
    if !regular_path(root, file, true) {
        return false;
    }
    let Ok(Mod::Module(module)) = parse_module_result(file, source) else {
        return false;
    };
    module.body.iter().all(|statement| match statement {
        Stmt::Pass(_) => true,
        Stmt::Expr(statement) => matches!(statement.value.as_ref(),
            Expr::Constant(value) if matches!(value.value, ast::Constant::Str(_))),
        _ => false,
    })
}

/// Check every component, because leaf metadata alone follows parent links.
fn regular_path(root: &Path, relative: &Path, file: bool) -> bool {
    if !matches!(entry_kind_at(root), Ok(EntryKind::Directory)) {
        return false;
    }
    let parts: Vec<_> = relative.components().collect();
    let mut path = root.to_path_buf();
    for (index, component) in parts.iter().enumerate() {
        let Component::Normal(part) = component else {
            return false;
        };
        path.push(part);
        let expected = if file && index + 1 == parts.len() {
            EntryKind::File
        } else {
            EntryKind::Directory
        };
        if !entry_kind_at(&path).is_ok_and(|kind| kind == expected) {
            return false;
        }
    }
    !file || !parts.is_empty()
}

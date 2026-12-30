//! Positive import custody for the bounded Python readings (#12952).
//!
//! Legacy module-value passes keep their stricter configured-path refusal.
//! This owner admits one additional root only when its source and every
//! competing spelling of the changed module can be checked physically.

use super::module_constants::mentions_identifier;
use super::module_value::{self, ForeignWrites};
use super::related_tests::owner_module_paths;
use super::source_facts::parse_module_result;
use crate::analysis::committed_source::{
    EntryKind, committed_bytes_at, committed_text_at, entry_kind_at, read_dir_at,
};
use crate::analysis::disk_spelling::entry_kind_exactly;
use rustpython_parser::ast::{self, Expr, Mod, Stmt};
use std::collections::{BTreeSet, HashMap};
use std::io::Read;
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
    if std::fs::metadata(&path).ok()?.len() > MAX_CONFIG_BYTES {
        return None;
    }
    let mut text = String::new();
    std::fs::File::open(path)
        .ok()?
        .take(MAX_CONFIG_BYTES + 1)
        .read_to_string(&mut text)
        .ok()?;
    (text.len() as u64 <= MAX_CONFIG_BYTES).then_some(text)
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

/// `foreign` is the raw per-file view, before the legacy configured-path
/// refusal marks its overloaded module-name bit. Never clear that bit on
/// the shared owner; only callers holding this positive fact may use it.
pub(super) fn module_import_unshadowed(
    root: &Path,
    file: &Path,
    sources: &HashMap<PathBuf, String>,
    roots: &BTreeSet<&Path>,
    extensions: Option<&BTreeSet<String>>,
    admission: ImportPathAdmission,
    foreign: &ForeignWrites,
) -> bool {
    if !admission.admitted()
        || !sources.contains_key(file)
        || !module_file_components(file)
        || !regular_path(root, file, true)
        || foreign.shares_module_name()
        || module_value::extension_beside(root, file)
        || module_value::compiled_package_shadow(root, roots, file)
        || extensions.is_none_or(|names| module_value::shadowed_by_extension(names, file))
        || (admission == ImportPathAdmission::CanonicalSrc && !file.starts_with(Path::new("src")))
        || !own_package_chain(root, file, sources)
    {
        return false;
    }
    // Every spelling accepted by the consumers must refer to this file.
    // This includes `src.fx.core` as well as the src-layout `fx.core`.
    owner_module_paths(file).iter().all(|module| {
        !module.is_empty()
            && !module_value::names_stdlib_module(module)
            && roots.iter().all(|base| {
                regular_path(root, base, false)
                    && module_route_unshadowed(root, base, module, file, sources)
            })
    })
}

/// Whether an import of `file`'s module, by any of its dotted names, may load
/// something else: another file or package under one of the import roots, or
/// an entry a workspace file that spells the module's name puts into
/// `sys.modules` (#21506). Package initializers are not read here; what they
/// import does not change which file answers.
pub(super) fn another_module_answers(
    root: &Path,
    file: &Path,
    sources: &HashMap<PathBuf, String>,
    roots: &BTreeSet<&Path>,
) -> bool {
    let exists = |path: PathBuf| std::fs::symlink_metadata(root.join(path)).is_ok();
    let on_disk = owner_module_paths(file).iter().any(|module| {
        let parts: Vec<&str> = module.split('.').collect();
        roots.iter().any(|base| {
            let mut directory = base.to_path_buf();
            parts.iter().any(|part| {
                directory.push(part);
                let source = directory.with_extension("py");
                let initializer = directory.join("__init__.py");
                let own_package = initializer == file || file.starts_with(&directory);
                // A package directory answers before a file beside it.
                let beside = source != file && !(own_package && exists(initializer.clone()));
                let compiled = |path: &Path| exists(path.with_extension("pyc"));
                (beside && (compiled(&source) || exists(source)))
                    || (!own_package && (compiled(&initializer) || exists(initializer)))
            })
        })
    });
    // Python reads `fx.core.py` as no module at all, and finds nothing below a
    // folder `fx.extra`: `import fx.extra.core` looks for `fx/extra/core.py`.
    let dotted_folder = file.parent().is_some_and(|folder| {
        folder
            .iter()
            .any(|part| part.to_string_lossy().contains('.'))
    });
    let Some(name) =
        module_name(file).filter(|name| !dotted_folder && !name.contains(['.', '-', ' ']))
    else {
        return true;
    };
    on_disk
        || sources.iter().any(|(_, source)| {
            source.contains("modules")
                && mentions_identifier(source, "sys")
                && mentions_identifier(source, "modules")
                && mentions_identifier(source, name)
        })
}

/// The last part of `file`'s dotted module name.
fn module_name(file: &Path) -> Option<&str> {
    if file.file_name()? == "__init__.py" {
        file.parent()?.file_name()?.to_str()
    } else {
        file.file_stem()?.to_str()
    }
}

/// Words that write an attribute or a namespace of another module's objects.
const OUTSIDE_WRITERS: [&str; 12] = [
    "setattr",
    "delattr",
    "__setattr__",
    "__delattr__",
    "__globals__",
    "f_globals",
    "__dict__",
    "vars",
    "exec",
    "get_objects",
    "get_referrers",
    "get_referents",
];

/// Whether a file is production code: neither a test file nor `conftest.py`.
fn is_production(path: &Path) -> bool {
    !super::is_test_file(path) && path.file_name().is_none_or(|own| own != "conftest.py")
}

/// Whether some workspace file changes how Python finds modules, so that an
/// import of `file`'s module may load something no scan of paths shows: an
/// import hook, a package that extends its `__path__`, a site directory, an
/// archive or a file of the module's name put on `sys.path`, or a
/// `sys.modules` entry under a name production code builds.
pub(super) fn imports_rerouted(file: &Path, sources: &HashMap<PathBuf, String>) -> bool {
    let twin = || {
        sources.keys().any(|path| {
            path != file && module_name(path).is_some() && module_name(path) == module_name(file)
        })
    };
    sources.iter().any(|(path, source)| {
        ["meta_path", "path_hooks", "__path__", "addsitedir"]
            .iter()
            .any(|word| mentions_identifier(source, word))
            || (is_production(path) && mentions_identifier(source, "f_globals"))
            || (is_production(path) && stores_built_module_name(source))
            || (mentions_identifier(source, "sys")
                && mentions_identifier(source, "path")
                && ([".zip", ".whl", ".egg"]
                    .iter()
                    .any(|end| source.contains(end))
                    || twin()))
    })
}

/// Whether `source` stores into `modules[...]` under a key that is neither a
/// plain text nor its own `__name__`.
fn stores_built_module_name(source: &str) -> bool {
    source.match_indices("modules[").any(|(at, opening)| {
        let rest = &source[at + opening.len()..];
        let line = rest.lines().next().unwrap_or_default();
        let Some((key, after)) = line.split_once(']') else {
            return true;
        };
        let after = after.trim_start();
        let stored = after.starts_with('=') && !after.starts_with("==");
        let key = key.trim();
        let plain = key == "__name__"
            || ['"', '\''].iter().any(|quote| {
                key.strip_prefix(*quote)
                    .and_then(|key| key.strip_suffix(*quote))
                    .is_some_and(|key| !key.contains(*quote))
            });
        stored && !plain
    })
}

/// Whether a production file that spells the module's name can write into the
/// module or its classes without an assignment that names the attribute
/// (`type.__setattr__(Ledger, "_pad", fake)`,
/// `render.__globals__["_pad"] = fake`). Test files and `conftest.py` are left
/// to the caller, which reads the ones over its test.
pub(super) fn another_module_writes(file: &Path, sources: &HashMap<PathBuf, String>) -> bool {
    let Some(name) = module_name(file) else {
        return true;
    };
    sources.iter().any(|(path, source)| {
        path != file
            && is_production(path)
            && source.contains(name)
            && OUTSIDE_WRITERS
                .iter()
                .any(|word| mentions_identifier(source, word))
            && mentions_identifier(source, name)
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
    import_roots.contains(Path::new(""))
        && extension_names
            .is_some_and(|names| !super::module_value::shadowed_by_extension(names, module))
        && !super::module_value::compiled_package_shadow(root, import_roots, module)
        && import_roots.iter().all(|directory| {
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
        .is_some_and(|ch| ch.is_ascii_alphabetic() || ch == '_')
        && characters.all(|ch| ch.is_ascii_alphanumeric() || ch == '_')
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

fn own_package_chain(root: &Path, file: &Path, sources: &HashMap<PathBuf, String>) -> bool {
    let Some(parent) = file.parent() else {
        return false;
    };
    for directory in parent
        .ancestors()
        .take_while(|path| !path.as_os_str().is_empty())
    {
        let Some(initializer) = source_initializer(root, directory) else {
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
        let Some(initializer) = source_initializer(root, &directory) else {
            return false;
        };
        if initializer {
            let init = directory.join("__init__.py");
            if !own.starts_with(&directory)
                || (init != own && !inert_initializer(root, &init, sources))
            {
                return false;
            }
        }
    }
    true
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

fn inert_initializer(root: &Path, file: &Path, sources: &HashMap<PathBuf, String>) -> bool {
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

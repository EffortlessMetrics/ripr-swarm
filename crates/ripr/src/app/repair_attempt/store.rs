//! Typed repair-attempt store identity and the one resolver that owns it.
//!
//! Repository, root, store, and attempt identities stay separate. Before,
//! status, and after consume this resolver; they do not search parent
//! directories, sibling worktrees, or a newest-mtime folder, and they never
//! fall back from an explicit store to the default.

use crate::agent::loop_commands::lexically_clean;
use crate::output::path::display_path;
use serde::{Deserialize, Serialize};
use std::path::{Component, Path, PathBuf};

use super::REPAIR_ATTEMPT_DIRECTORY;

pub(crate) const REPAIR_ATTEMPT_STORE_SCHEMA_VERSION: &str = "0.1";

/// How a caller names the store. The default is the repository-local
/// `target/ripr/repair-attempts` directory. An explicit locator is accepted
/// only as typed input and is resolved against the selected repository root,
/// never against process CWD independently of that root.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum RepairAttemptStoreLocator<'a> {
    Default,
    Explicit(&'a Path),
}

/// Whether the caller is preparing a new attempt (the store may be created)
/// or opening an existing store (missing explicit stores fail closed).
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum RepairAttemptStoreAccess {
    Prepare,
    Open,
}

/// Portable store identity retained on a manifest. Absolute checkout spelling
/// is diagnostic on the runtime ref, not this identity.
#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct RepairAttemptStoreIdentity {
    pub(crate) schema_version: String,
    pub(crate) location_class: RepairAttemptStoreLocationClass,
    pub(crate) locator: String,
}

#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum RepairAttemptStoreLocationClass {
    DefaultRepository,
    ExplicitRepository,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum RepairAttemptStoreCurrentness {
    Present,
    Missing,
}

/// Runtime store authority: repository root, portable locator, concrete path,
/// class, filesystem identity, and currentness. One resolved value is shared
/// by before, status, and after.
#[derive(Clone, Debug, Eq, PartialEq)]
pub(crate) struct RepairAttemptStoreRef {
    canonical_root: PathBuf,
    locator: String,
    resolved_path: PathBuf,
    location_class: RepairAttemptStoreLocationClass,
    filesystem_identity: Option<String>,
    currentness: RepairAttemptStoreCurrentness,
    limitations: Vec<String>,
}

impl RepairAttemptStoreIdentity {
    pub(crate) fn default_repository() -> Self {
        Self {
            schema_version: REPAIR_ATTEMPT_STORE_SCHEMA_VERSION.to_string(),
            location_class: RepairAttemptStoreLocationClass::DefaultRepository,
            locator: REPAIR_ATTEMPT_DIRECTORY.to_string(),
        }
    }

    #[cfg_attr(
        not(test),
        expect(
            dead_code,
            reason = "identity helper for store-class equality; tests pin default vs explicit"
        )
    )]
    pub(crate) fn is_default(&self) -> bool {
        self.location_class == RepairAttemptStoreLocationClass::DefaultRepository
            && self.locator == REPAIR_ATTEMPT_DIRECTORY
    }
}

impl RepairAttemptStoreRef {
    pub(crate) fn canonical_root(&self) -> &Path {
        &self.canonical_root
    }

    pub(crate) fn locator(&self) -> &str {
        &self.locator
    }

    pub(crate) fn resolved_path(&self) -> &Path {
        &self.resolved_path
    }

    pub(crate) fn location_class(&self) -> RepairAttemptStoreLocationClass {
        self.location_class
    }

    pub(crate) fn is_default(&self) -> bool {
        self.location_class == RepairAttemptStoreLocationClass::DefaultRepository
    }

    pub(crate) fn currentness(&self) -> RepairAttemptStoreCurrentness {
        self.currentness
    }

    #[cfg_attr(
        not(test),
        expect(
            dead_code,
            reason = "filesystem identity is diagnostic on the runtime ref; tests pin present stores"
        )
    )]
    pub(crate) fn filesystem_identity(&self) -> Option<&str> {
        self.filesystem_identity.as_deref()
    }

    pub(crate) fn limitations(&self) -> &[String] {
        &self.limitations
    }

    pub(crate) fn identity(&self) -> RepairAttemptStoreIdentity {
        RepairAttemptStoreIdentity {
            schema_version: REPAIR_ATTEMPT_STORE_SCHEMA_VERSION.to_string(),
            location_class: self.location_class,
            locator: self.locator.clone(),
        }
    }

    /// Identity retained on the manifest. Default-store manifests omit the
    /// field so ordinary before → after bytes stay compatible.
    pub(crate) fn manifest_identity(&self) -> Option<RepairAttemptStoreIdentity> {
        if self.is_default() {
            None
        } else {
            Some(self.identity())
        }
    }

    pub(crate) fn attempt_directory(&self, attempt_id: &super::RepairAttemptId) -> PathBuf {
        self.resolved_path.join(attempt_id.as_str())
    }

    pub(crate) fn matches_manifest(
        &self,
        declared: Option<&RepairAttemptStoreIdentity>,
    ) -> Result<(), String> {
        let expected = declared
            .cloned()
            .unwrap_or_else(RepairAttemptStoreIdentity::default_repository);
        if expected.schema_version != REPAIR_ATTEMPT_STORE_SCHEMA_VERSION {
            return Err(format!(
                "repair attempt store schema must be {REPAIR_ATTEMPT_STORE_SCHEMA_VERSION}, got {}; use a store created by this ripr version, or start a new one with `ripr agent repair --store <path>`",
                expected.schema_version
            ));
        }
        let actual = self.identity();
        if expected.location_class != actual.location_class || expected.locator != actual.locator {
            return Err(format!(
                "repair attempt belongs to store `{}` ({:?}), not `{}` ({:?}); an attempt ID from one store cannot resolve through another; pass the matching `--store`, or omit it to use the default store",
                expected.locator, expected.location_class, actual.locator, actual.location_class
            ));
        }
        Ok(())
    }

    pub(crate) fn quoted_store_flag(&self) -> String {
        if self.is_default() {
            String::new()
        } else {
            quoted_store_flag(Some(Path::new(&self.locator)))
        }
    }
}

/// CLI `--store PATH` fragment for recovery and status follow-up commands.
/// Default invocations omit the flag so ordinary bytes stay compatible.
pub(crate) fn quoted_store_flag(store: Option<&Path>) -> String {
    match store {
        Some(path) if !path.as_os_str().is_empty() => format!(
            " --store {}",
            crate::agent::loop_commands::shell_arg(&path.to_string_lossy())
        ),
        _ => String::new(),
    }
}

pub(crate) fn quoted_store_flag_from_identity(
    identity: Option<&RepairAttemptStoreIdentity>,
) -> String {
    match identity {
        Some(identity)
            if identity.location_class != RepairAttemptStoreLocationClass::DefaultRepository =>
        {
            quoted_store_flag(Some(Path::new(&identity.locator)))
        }
        _ => String::new(),
    }
}

pub(crate) fn resolve_store(
    root: &Path,
    store: Option<&Path>,
    access: RepairAttemptStoreAccess,
) -> Result<RepairAttemptStoreRef, String> {
    resolve_repair_attempt_store(
        root,
        match store {
            None => RepairAttemptStoreLocator::Default,
            Some(path) => RepairAttemptStoreLocator::Explicit(path),
        },
        access,
    )
}

pub(crate) fn resolve_repair_attempt_store(
    root: &Path,
    locator: RepairAttemptStoreLocator<'_>,
    access: RepairAttemptStoreAccess,
) -> Result<RepairAttemptStoreRef, String> {
    let canonical_root = root.canonicalize().map_err(|error| {
        format!(
            "canonicalize repair attempt repository root {} failed: {error}",
            root.display()
        )
    })?;
    let requested = match locator {
        RepairAttemptStoreLocator::Default => PathBuf::from(REPAIR_ATTEMPT_DIRECTORY),
        RepairAttemptStoreLocator::Explicit(path) => {
            validate_explicit_locator(path)?;
            path.to_path_buf()
        }
    };
    if requested
        .components()
        .any(|component| matches!(component, Component::ParentDir))
    {
        return Err(format!(
            "repair attempt store {} is not contained in repository root {}; traversal components are refused; pass a `--store` path inside the repository",
            display_path(&requested),
            display_path(&canonical_root)
        ));
    }
    let joined = if requested.is_absolute() {
        requested.clone()
    } else {
        canonical_root.join(&requested)
    };
    let cleaned = lexically_clean(&joined);
    if path_escapes_root(&canonical_root, &cleaned) {
        return Err(format!(
            "repair attempt store {} is not contained in repository root {}; pass a `--store` path inside the repository",
            display_path(&requested),
            display_path(&canonical_root)
        ));
    }
    let relative = relative_locator(&canonical_root, &cleaned)?;
    if relative.is_empty() {
        return Err(
            "repair attempt store cannot be the repository root; name a directory inside it"
                .to_string(),
        );
    }

    let exists = cleaned.exists();
    if exists {
        if !cleaned.is_dir() {
            return Err(format!(
                "repair attempt store {} is not a directory; pass a directory path as `--store`, or remove the file in the way",
                display_path(&cleaned)
            ));
        }
        let canonical_store = canonicalize_no_escape(&cleaned)?;
        if path_escapes_root(&canonical_root, &canonical_store) {
            return Err(format!(
                "repair attempt store {} escapes repository root {} through a symlink or junction",
                display_path(&requested),
                display_path(&canonical_root)
            ));
        }
        let canonical_relative = relative_locator(&canonical_root, &canonical_store)?;
        if store_spelling_is_rejected_alias(&relative, &canonical_relative) {
            return Err(format!(
                "repair attempt store {} is a symlink, junction, or case-fold alias of `{}`; store identity uses the concrete contained locator, and aliases are rejected",
                display_path(&requested),
                canonical_relative
            ));
        }
        store_open_spelling_matches_disk(&cleaned, &canonical_store)?;
        return Ok(store_ref(
            canonical_root,
            canonical_relative,
            canonical_store,
            RepairAttemptStoreCurrentness::Present,
        ));
    }

    match (locator, access) {
        (RepairAttemptStoreLocator::Explicit(_), RepairAttemptStoreAccess::Open) => Err(format!(
            "explicit repair attempt store `{}` is missing or unreadable under {}; it does not fall back to the default store `{}`; create the store directory, or drop `--store` to use the default",
            relative,
            display_path(&canonical_root),
            REPAIR_ATTEMPT_DIRECTORY
        )),
        (RepairAttemptStoreLocator::Default, RepairAttemptStoreAccess::Open) => Ok(store_ref(
            canonical_root,
            relative,
            cleaned,
            RepairAttemptStoreCurrentness::Missing,
        )),
        (_, RepairAttemptStoreAccess::Prepare) => {
            validate_prepare_ancestors(&canonical_root, &cleaned)?;
            std::fs::create_dir_all(&cleaned).map_err(|error| {
                format!(
                    "create repair attempt store {} failed: {error}",
                    display_path(&cleaned)
                )
            })?;
            let canonical_store = canonicalize_no_escape(&cleaned)?;
            if path_escapes_root(&canonical_root, &canonical_store) {
                let _ = std::fs::remove_dir_all(&cleaned);
                return Err(format!(
                    "repair attempt store {} escaped repository root {} while being created",
                    display_path(&requested),
                    display_path(&canonical_root)
                ));
            }
            let canonical_relative = relative_locator(&canonical_root, &canonical_store)?;
            if store_spelling_is_rejected_alias(&relative, &canonical_relative) {
                let _ = std::fs::remove_dir_all(&cleaned);
                return Err(format!(
                    "repair attempt store {} is a symlink, junction, or case-fold alias of `{}`; store identity uses the concrete contained locator, and aliases are rejected",
                    display_path(&requested),
                    canonical_relative
                ));
            }
            Ok(store_ref(
                canonical_root,
                canonical_relative,
                canonical_store,
                RepairAttemptStoreCurrentness::Present,
            ))
        }
    }
}

fn store_ref(
    canonical_root: PathBuf,
    locator: String,
    resolved_path: PathBuf,
    currentness: RepairAttemptStoreCurrentness,
) -> RepairAttemptStoreRef {
    let location_class = if locator == REPAIR_ATTEMPT_DIRECTORY {
        RepairAttemptStoreLocationClass::DefaultRepository
    } else {
        RepairAttemptStoreLocationClass::ExplicitRepository
    };
    let filesystem_identity = (currentness == RepairAttemptStoreCurrentness::Present)
        .then(|| display_path(&resolved_path));
    RepairAttemptStoreRef {
        canonical_root,
        locator,
        resolved_path,
        location_class,
        filesystem_identity,
        currentness,
        limitations: vec![
            "concrete path spelling is for access and diagnostics; store identity is the repository-relative locator".to_string(),
            "this store identity does not prove an attempt is current, correct, or useful".to_string(),
        ],
    }
}

fn validate_explicit_locator(path: &Path) -> Result<(), String> {
    let raw = path.as_os_str();
    if raw.is_empty() {
        return Err("repair attempt --store requires a non-empty path; pass a directory such as `--store target/ripr/repair-attempts`".to_string());
    }
    let text = path.to_string_lossy();
    if text.trim().is_empty() {
        return Err("repair attempt --store requires a non-empty path; pass a directory such as `--store target/ripr/repair-attempts`".to_string());
    }
    if is_unsupported_unc(&text) {
        return Err(format!(
            "repair attempt store {} uses unsupported UNC or share spelling; name a repository-contained path",
            display_path(path)
        ));
    }
    if is_drive_relative(&text) {
        return Err(format!(
            "repair attempt store {} is a drive-relative path; use a root-contained relative path or an absolute path inside the selected repository",
            display_path(path)
        ));
    }
    Ok(())
}

fn is_unsupported_unc(text: &str) -> bool {
    let trimmed = text.trim();
    let bytes = trimmed.as_bytes();
    let unc_shape = bytes.starts_with(br"\\") || (cfg!(windows) && bytes.starts_with(b"//"));
    if !unc_shape {
        return false;
    }
    // A verbatim local-volume spelling is not a network share: canonicalized
    // repository roots and resolved store paths carry the verbatim drive form
    // on Windows, so it flows into containment instead of failing as UNC
    // (#6855). Verbatim UNC, device, and volume-GUID spellings stay
    // unsupported.
    if cfg!(windows) && is_verbatim_disk_path(trimmed) {
        return false;
    }
    true
}

/// Whether `text` names a local volume through the verbatim drive form (two
/// separators, `?`, one separator, a drive letter, a colon, one separator),
/// in either slash style. Byte-level so no verbatim literal with a drive
/// prefix is committed to tracked source.
fn is_verbatim_disk_path(text: &str) -> bool {
    fn is_separator(byte: u8) -> bool {
        byte == b'\\' || byte == b'/'
    }

    let bytes = text.as_bytes();
    bytes.len() >= 7
        && is_separator(bytes[0])
        && is_separator(bytes[1])
        && bytes[2] == b'?'
        && is_separator(bytes[3])
        && bytes[4].is_ascii_alphabetic()
        && bytes[5] == b':'
        && is_separator(bytes[6])
}

fn is_drive_relative(text: &str) -> bool {
    let bytes = text.as_bytes();
    bytes.len() >= 2
        && bytes[0].is_ascii_alphabetic()
        && bytes[1] == b':'
        && bytes
            .get(2)
            .is_none_or(|next| *next != b'\\' && *next != b'/')
}

/// Whether the caller's contained locator spelling must be refused as an alias
/// of the canonical contained locator (#4981 item 6 on Windows).
fn store_spelling_is_rejected_alias(requested: &str, canonical: &str) -> bool {
    if requested == canonical {
        return false;
    }
    if cfg!(windows) {
        requested.eq_ignore_ascii_case(canonical)
    } else {
        true
    }
}

/// On case-insensitive volumes, canonicalize can preserve the caller's spelling
/// even when the on-disk directory name differs (#4981 item 6).
fn store_open_spelling_matches_disk(
    requested: &Path,
    canonical_store: &Path,
) -> Result<(), String> {
    if !cfg!(windows) {
        return Ok(());
    }
    let Some(parent) = canonical_store.parent() else {
        return Ok(());
    };
    let Some(requested_name) = requested.file_name() else {
        return Ok(());
    };
    let entries = std::fs::read_dir(parent).map_err(|error| {
        format!(
            "read repair attempt store parent {} failed: {error}",
            display_path(parent)
        )
    })?;
    for entry in entries {
        let entry = entry.map_err(|error| {
            format!(
                "read repair attempt store parent {} failed: {error}",
                display_path(parent)
            )
        })?;
        if entry.path() == canonical_store && entry.file_name() != requested_name {
            return Err(format!(
                "repair attempt store {} is a symlink, junction, or case-fold alias of `{}`; store identity uses the concrete contained locator, and aliases are rejected",
                display_path(requested),
                display_path(canonical_store)
            ));
        }
    }
    Ok(())
}

pub(crate) fn path_escapes_root(root: &Path, candidate: &Path) -> bool {
    let mut leftover = candidate.components();
    for expected in root.components() {
        match leftover.next() {
            Some(actual) if components_match(expected, actual) => {}
            _ => return true,
        }
    }
    false
}

fn components_match(left: Component<'_>, right: Component<'_>) -> bool {
    if left == right {
        return true;
    }
    if cfg!(windows)
        && let (Component::Prefix(left_prefix), Component::Prefix(right_prefix)) = (left, right)
    {
        return left_prefix
            .as_os_str()
            .eq_ignore_ascii_case(right_prefix.as_os_str());
    }
    false
}

fn relative_locator(root: &Path, path: &Path) -> Result<String, String> {
    let relative = path.strip_prefix(root).map_err(|_prefix| {
        format!(
            "repair attempt store {} is not contained in repository root {}; pass a `--store` path inside the repository",
            display_path(path),
            display_path(root)
        )
    })?;
    let mut locator = String::new();
    for component in relative.components() {
        match component {
            Component::Normal(part) => {
                if !locator.is_empty() {
                    locator.push('/');
                }
                locator.push_str(&part.to_string_lossy());
            }
            Component::CurDir => {}
            Component::ParentDir | Component::Prefix(_) | Component::RootDir => {
                return Err(format!(
                    "repair attempt store {} is not a portable repository-relative locator; pass `--store` a relative path with forward slashes",
                    display_path(path)
                ));
            }
        }
    }
    Ok(locator)
}

fn canonicalize_no_escape(path: &Path) -> Result<PathBuf, String> {
    path.canonicalize().map_err(|error| {
        format!(
            "canonicalize repair attempt store {} failed: {error}",
            display_path(path)
        )
    })
}

/// Canonicalize the deepest existing ancestor before `create_dir_all` so a
/// missing child under an escaping or aliasing parent is refused without
/// creating directories outside the selected root.
fn validate_prepare_ancestors(canonical_root: &Path, cleaned: &Path) -> Result<(), String> {
    let mut current = cleaned.parent().ok_or_else(|| {
        format!(
            "repair attempt store {} is missing a parent directory",
            display_path(cleaned)
        )
    })?;
    loop {
        match current.symlink_metadata() {
            Ok(_) => {
                let canonical = current.canonicalize().map_err(|error| {
                    format!(
                        "repair attempt store parent {} is a dangling symlink, junction, or unreadable alias: {error}",
                        display_path(current)
                    )
                })?;
                if path_escapes_root(canonical_root, &canonical) {
                    return Err(format!(
                        "repair attempt store {} escapes repository root {} through a symlink or junction",
                        display_path(cleaned),
                        display_path(canonical_root)
                    ));
                }
                let lexical = lexically_clean(current);
                let lexical_rel = relative_locator(canonical_root, &lexical).unwrap_or_default();
                let canonical_rel =
                    relative_locator(canonical_root, &canonical).unwrap_or_default();
                if lexical_rel != canonical_rel {
                    return Err(format!(
                        "repair attempt store {} is a symlink, junction, or case-fold alias of `{canonical_rel}`; store identity uses the concrete contained locator, and aliases are rejected",
                        display_path(cleaned)
                    ));
                }
                return Ok(());
            }
            Err(_) => {
                current = current.parent().ok_or_else(|| {
                    format!(
                        "repair attempt store {} has no existing ancestor under {}",
                        display_path(cleaned),
                        display_path(canonical_root)
                    )
                })?;
            }
        }
    }
}

#[cfg(test)]
mod tests;

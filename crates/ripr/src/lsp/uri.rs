use crate::output::path::path_identity_key_on;
use std::path::{Component, Path, PathBuf};
use tower_lsp_server::ls_types::Uri;

mod percent_codec {
    pub(super) fn decode_uri_path(path: &str) -> Option<String> {
        String::from_utf8(decode_uri_bytes(path)?).ok()
    }

    pub(super) fn decode_uri_bytes(path: &str) -> Option<Vec<u8>> {
        let bytes = path.as_bytes();
        let mut decoded = Vec::with_capacity(bytes.len());
        let mut index = 0;
        while index < bytes.len() {
            if bytes[index] == b'%' {
                let high = hex_value(*bytes.get(index + 1)?)?;
                let low = hex_value(*bytes.get(index + 2)?)?;
                decoded.push((high << 4) | low);
                index += 3;
            } else {
                decoded.push(bytes[index]);
                index += 1;
            }
        }
        Some(decoded)
    }

    pub(super) fn encode_uri_path(path: &str) -> String {
        encode_uri_bytes(path.as_bytes())
    }

    pub(super) fn encode_uri_bytes(path: &[u8]) -> String {
        let mut encoded = String::new();
        for &byte in path {
            match byte {
                b'A'..=b'Z'
                | b'a'..=b'z'
                | b'0'..=b'9'
                | b'-'
                | b'.'
                | b'_'
                | b'~'
                | b'/'
                | b':' => encoded.push(byte as char),
                _ => encoded.push_str(&format!("%{byte:02X}")),
            }
        }
        encoded
    }

    fn hex_value(byte: u8) -> Option<u8> {
        match byte {
            b'0'..=b'9' => Some(byte - b'0'),
            b'a'..=b'f' => Some(byte - b'a' + 10),
            b'A'..=b'F' => Some(byte - b'A' + 10),
            _ => None,
        }
    }
}

mod windows_paths {
    pub(super) fn is_windows_drive_uri_path(path: &str) -> bool {
        let bytes = path.as_bytes();
        bytes.len() >= 3 && bytes[0] == b'/' && bytes[2] == b':' && bytes[1].is_ascii_alphabetic()
    }

    /// Whether a native path spelling is Windows-only and therefore ambiguous
    /// on a non-Windows host: a drive-letter or UNC-prefixed text containing
    /// `\`. On Unix that text is one literal (relative) filename, which would
    /// share a URI with the slash spelling, so the encoder refuses it there.
    pub(super) fn is_foreign_windows_spelling(path: &str) -> bool {
        let bytes = path.as_bytes();
        !cfg!(windows)
            && ((is_windows_drive_path(path) && bytes.get(2) == Some(&b'\\'))
                || path.starts_with("\\\\"))
    }

    /// `/X:` followed by anything but `/` (or nothing): a drive-relative shape
    /// that no host admits as a drive path. Takes the still-rooted bytes.
    pub(super) fn is_drive_relative_shape(rooted: &[u8]) -> bool {
        rooted.len() >= 3
            && rooted[0] == b'/'
            && rooted[1].is_ascii_alphabetic()
            && rooted[2] == b':'
            && rooted.get(3) != Some(&b'/')
    }

    pub(super) fn is_windows_drive_path(path: &str) -> bool {
        let bytes = path.as_bytes();
        bytes.len() >= 2 && bytes[1] == b':' && bytes[0].is_ascii_alphabetic()
    }
}

/// Encode a local path as a `file:` URI. The inverse of
/// [`path_from_file_uri`]: every `Ok` decodes back to the same path (UTF-8
/// paths through [`normalized_file_uri_path`] after `..` collapse, non-UTF-8
/// Unix paths byte-exactly through `non_utf8_path_from_file_uri`). On a
/// non-Windows host a drive-letter or UNC text containing `\` is a Windows
/// spelling that would alias its slash form, so it is refused instead of
/// emitted; Windows hosts convert `\` to `/`. A UNC, extended-length (`\\?\...`), or device (`\\.\...`)
/// spelling normalizes to a doubled leading separator, which this local-only
/// decoder rejects; refuse that at emission rather than publishing a URI that
/// would later read as no file at all.
///
/// A `..` segment in a path this process built is collapsed before encoding.
/// Callers join real files that way (`crates/ripr/../../fixtures/...`). The
/// decoder still refuses a client URI that contains `..`. A relative path
/// whose `..` escapes its own prefix cannot be collapsed without a root, so
/// it is refused instead of emitted with a parent segment.
pub(super) fn file_uri_for_path(path: &Path) -> Result<Uri, String> {
    let Some(text) = path.to_str() else {
        return non_utf8_file_uri_for_path(path);
    };
    if windows_paths::is_foreign_windows_spelling(text) {
        return Err(format!(
            "refusing to build a local file URI for the Windows-style spelling {} on a non-Windows host; use a path spelled for this host",
            path.display()
        ));
    }
    let normalized = if cfg!(windows) {
        text.replace('\\', "/")
    } else {
        text.to_string()
    };
    if normalized.starts_with("//") {
        return Err(format!(
            "refusing to build a local file URI for the network-share path {}; use a local path inside the workspace",
            path.display()
        ));
    }
    let Some(collapsed) = collapse_parent_segments(&normalized) else {
        return Err(format!(
            "refusing to build a local file URI for a relative path that escapes its prefix {}; use a path that stays inside the workspace",
            path.display()
        ));
    };
    let uri = format!("file://{}", rooted_uri_path(encode_uri_path(&collapsed)));
    uri.parse()
        .map_err(|err| format!("failed to build LSP file URI for {}: {err}; open a file with a plain local path under the workspace", path.display()))
}

/// Root an encoded path for the URI. On a non-Windows host a first segment of
/// the shape `x:name` (a legitimate Unix name such as `a:b\c.rs`) would read as
/// a refused drive-relative path, so it is emitted as `/./x:name`, a form the
/// decoder admits and strips back to `/x:name`. A real drive-letter path is
/// untouched, and a real drive-relative one is still refused by the decoder.
fn rooted_uri_path(encoded: String) -> String {
    let rooted = if encoded.starts_with('/') {
        encoded
    } else {
        format!("/{encoded}")
    };
    if !cfg!(windows) && windows_paths::is_drive_relative_shape(rooted.as_bytes()) {
        format!("/.{rooted}")
    } else {
        rooted
    }
}

/// A path that is not valid UTF-8 (Unix) is encoded from its raw bytes, so two
/// distinct such paths never collapse to one U+FFFD spelling; the decoder maps
/// such a URI back to the exact byte path. A `..` segment cannot be collapsed on raw
/// bytes, and an unpaired-surrogate Windows path has no byte encoding, so both
/// are refused.
fn non_utf8_file_uri_for_path(path: &Path) -> Result<Uri, String> {
    #[cfg(unix)]
    {
        use std::os::unix::ffi::OsStrExt;
        let bytes = path.as_os_str().as_bytes();
        if bytes.starts_with(b"//") || bytes.split(|byte| *byte == b'/').any(|s| s == b"..") {
            return Err(format!(
                "refusing to build a local file URI for the non-UTF-8 path {}; rename the file so its path is valid UTF-8",
                path.display()
            ));
        }
        let encoded = percent_codec::encode_uri_bytes(bytes);
        let uri = format!("file://{}", rooted_uri_path(encoded));
        uri.parse()
            .map_err(|err| format!("failed to build LSP file URI for {}: {err}; open a file with a plain local path under the workspace", path.display()))
    }
    #[cfg(not(unix))]
    {
        Err(format!(
            "refusing to build a local file URI for the non-UTF-8 path {}; rename the file so its path is valid UTF-8",
            path.display()
        ))
    }
}

pub(super) fn path_from_file_uri(uri: &Uri) -> Option<PathBuf> {
    normalized_file_uri_path(uri)
        .map(PathBuf::from)
        .or_else(|| non_utf8_path_from_file_uri(uri))
}

/// Unix inverse of [`non_utf8_file_uri_for_path`]: a local URI whose percent
/// decoding is not UTF-8 names that exact byte path, so emitted URIs round-trip
/// and distinct byte paths stay distinct. The same admission rules apply as for
/// UTF-8 paths (local authority, no NUL, no UNC `//`, no `..` segment); `\` is
/// an ordinary byte. Windows has no raw-byte path, so it admits nothing here.
fn non_utf8_path_from_file_uri(uri: &Uri) -> Option<PathBuf> {
    #[cfg(unix)]
    {
        use std::os::unix::ffi::OsStringExt;
        let bytes = percent_codec::decode_uri_bytes(local_uri_path_component(uri)?)?;
        if std::str::from_utf8(&bytes).is_ok()
            || bytes.contains(&0)
            || bytes.starts_with(b"//")
            || bytes
                .split(|byte| *byte == b'/')
                .any(|segment| segment == b"..")
        {
            return None;
        }
        // Same structural drive admission as the UTF-8 route, on exact bytes:
        // `/C:/x` drops its leading slash, `/C:x` is refused, and `/./x:name`
        // is the emitter's disambiguation for a legitimate `x:name` segment.
        let bytes = if let Some(rest) = bytes.strip_prefix(b"/./")
            && windows_paths::is_drive_relative_shape(&[b"/", rest].concat())
        {
            [b"/", rest].concat()
        } else if windows_paths::is_drive_relative_shape(&bytes) {
            return None;
        } else if bytes.len() >= 4
            && bytes[1].is_ascii_alphabetic()
            && bytes[2] == b':'
            && bytes[3] == b'/'
        {
            bytes[1..].to_vec()
        } else {
            bytes
        };
        Some(PathBuf::from(std::ffi::OsString::from_vec(bytes)))
    }
    #[cfg(not(unix))]
    {
        let _ = uri;
        None
    }
}

/// Prove that a projected path stays inside the selected workspace root.
/// Existing paths are canonicalized so symlink/junction escapes are rejected;
/// missing paths fall back to normalized lexical containment for diagnostics
/// and command payloads that refer to a future file.
///
/// A relative candidate that is really raw URI text is refused outright. When
/// [`normalized_file_uri_path`] rejects a URI, `state::document_path` keeps the
/// wire string as the document's path; that string begins with a scheme, so it
/// is relative and would otherwise join under every root and read as contained.
pub(super) fn path_is_within_root(root: &Path, path: &Path) -> bool {
    path_relative_to_root(root, path).is_some()
}

/// Resolve one admitted document to the producer's workspace-relative key.
/// Physical containment is established first. Retain an admitted lexical key
/// when available, so distinct in-workspace source aliases are not collapsed;
/// otherwise use the canonical-relative key for an aliased workspace root.
fn path_relative_to_root(root: &Path, path: &Path) -> Option<PathBuf> {
    path_relative_to_root_with(
        root,
        &canonical_or_normalized(root),
        path,
        &mut |candidate| canonical_or_normalized(candidate),
    )
}

/// The workspace-relative keys of many documents under one root (#11763).
/// Equivalent to calling [`file_uri_relative_to_root`] for each URI, but the
/// root is canonicalized once and, on hosts where a regular file's canonical
/// path is its parent's canonical path plus its name, each directory once for
/// the projector's lifetime. Nothing outlives the projector, so a symlink
/// changed between two refreshes is still seen.
pub(super) struct RelativeKeyProjector<'a> {
    root: &'a Path,
    canonical_root: PathBuf,
    directories: std::collections::HashMap<PathBuf, Option<PathBuf>>,
    /// Directory canonicalizations performed so far; the counting hook that
    /// lets a test prove the per-refresh reduction (#11763).
    directory_resolutions: usize,
}

impl<'a> RelativeKeyProjector<'a> {
    pub(super) fn new(root: &'a Path) -> Self {
        Self {
            root,
            canonical_root: canonical_or_normalized(root),
            directories: Default::default(),
            directory_resolutions: 0,
        }
    }

    #[cfg(all(test, unix))]
    pub(super) fn directory_resolutions(&self) -> usize {
        self.directory_resolutions
    }

    pub(super) fn relative(&mut self, uri: &Uri) -> Option<PathBuf> {
        let path = path_from_file_uri(uri)?;
        let directories = &mut self.directories;
        let resolutions = &mut self.directory_resolutions;
        path_relative_to_root_with(self.root, &self.canonical_root, &path, &mut |candidate| {
            canonical_candidate_with_directory_cache(candidate, directories, resolutions)
                .unwrap_or_else(|| canonical_or_normalized(candidate))
        })
    }

    /// [`file_uri_is_within_root`] over the projector's shared resolutions.
    pub(super) fn is_within_root(&mut self, uri: &Uri) -> bool {
        self.relative(uri).is_some()
    }
}

#[cfg(all(test, unix))]
pub(super) fn file_uris_relative_to_root<'a>(
    root: &Path,
    uris: impl IntoIterator<Item = &'a Uri>,
) -> Vec<PathBuf> {
    let mut projector = RelativeKeyProjector::new(root);
    uris.into_iter()
        .filter_map(|uri| projector.relative(uri))
        .collect()
}

/// `canonical_or_normalized(candidate)` for a candidate that is not a symlink
/// and has no `.`/`..` segment: its parent's canonical path plus its name.
/// Declines (`None`) for anything else, so the caller canonicalizes in full.
/// Case-insensitive hosts can normalize the file name's case, so they always
/// decline.
#[cfg(all(unix, not(target_os = "macos")))]
fn canonical_candidate_with_directory_cache(
    candidate: &Path,
    directories: &mut std::collections::HashMap<PathBuf, Option<PathBuf>>,
    resolutions: &mut usize,
) -> Option<PathBuf> {
    if !candidate.is_absolute()
        || !candidate
            .components()
            .all(|component| matches!(component, Component::RootDir | Component::Normal(_)))
    {
        return None;
    }
    let (parent, name) = (candidate.parent()?, candidate.file_name()?);
    match std::fs::symlink_metadata(candidate) {
        Ok(metadata) if !metadata.file_type().is_symlink() => {}
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => {}
        _ => return None,
    }
    let canonical_parent = directories
        .entry(parent.to_path_buf())
        .or_insert_with(|| {
            *resolutions += 1;
            canonicalize_with_missing_tail(parent)
        })
        .as_ref()?;
    Some(canonical_parent.join(name))
}

#[cfg(not(all(unix, not(target_os = "macos"))))]
fn canonical_candidate_with_directory_cache(
    _candidate: &Path,
    _directories: &mut std::collections::HashMap<PathBuf, Option<PathBuf>>,
    _resolutions: &mut usize,
) -> Option<PathBuf> {
    None
}

fn path_relative_to_root_with(
    root: &Path,
    canonical_root: &Path,
    path: &Path,
    canonicalize: &mut dyn FnMut(&Path) -> PathBuf,
) -> Option<PathBuf> {
    if !path.is_absolute() && carries_uri_separator(path) {
        return None;
    }
    let candidate = if path.is_absolute() {
        path.to_path_buf()
    } else {
        root.join(path)
    };
    let canonical_candidate = canonicalize(&candidate);
    let canonical_root = canonical_root.to_path_buf();
    let canonical_relative = relative_path_below(&canonical_root, &canonical_candidate)?;
    // Lexical collapse of `symlink/..` can name a different root or child.
    // Preserve the physical key for path/API callers carrying parent segments.
    if root
        .components()
        .chain(candidate.components())
        .any(|component| matches!(component, Component::ParentDir))
    {
        return Some(canonical_relative);
    }
    relative_path_below(&normalize_path(root), &normalize_path(&candidate))
        .or(Some(canonical_relative))
}

fn relative_path_below(root: &Path, candidate: &Path) -> Option<PathBuf> {
    if !paths_equal_or_below(root, candidate) {
        return None;
    }
    let relative = candidate
        .components()
        .skip(root.components().count())
        .collect::<PathBuf>();
    relative
        .components()
        .all(|component| matches!(component, Component::Normal(_)))
        .then_some(relative)
}

/// Whether a relative candidate's first component ends in a URI scheme
/// separator (`file:`). That is the shape of a raw-wire URI fallback, not of a
/// file path: `:` cannot appear in a Windows filename at all, and a
/// scheme-shaped first segment names a URI the decoder refused rather than a
/// file under the root. Unix does permit `:` inside a filename, so this is a
/// deliberate fail-closed lexical guard rather than a portable statement about
/// Unix path syntax.
fn carries_uri_separator(path: &Path) -> bool {
    match path.components().next() {
        Some(Component::Normal(value)) => value.to_string_lossy().ends_with(':'),
        _ => false,
    }
}

#[cfg(test)]
pub(super) fn file_uri_is_within_root(root: &Path, uri: &Uri) -> bool {
    path_from_file_uri(uri).is_some_and(|path| path_is_within_root(root, &path))
}

pub(super) fn file_uri_relative_to_root(root: &Path, uri: &Uri) -> Option<PathBuf> {
    path_relative_to_root(root, &path_from_file_uri(uri)?)
}

/// Whether a document can be dropped from the open-`.rs` index without
/// resolving it against the filesystem. True only when the lexical key is
/// certain to be the key [`file_uri_relative_to_root`] would return and that
/// key does not end in `.rs`: no `..` segment anywhere (so the physical key is
/// never preferred) and the normalized path sits lexically below the
/// normalized root. In that case the full resolution returns either `None`
/// (physical containment fails) or the lexical key, and both are excluded from
/// the index. Every other shape (aliased roots, parent segments, unadmitted
/// URIs) falls through to the full fail-closed resolution.
pub(super) fn file_uri_is_lexically_non_rust(root: &Path, uri: &Uri) -> bool {
    let Some(path) = path_from_file_uri(uri) else {
        return false;
    };
    let candidate = if path.is_absolute() {
        path
    } else {
        root.join(path)
    };
    if root
        .components()
        .chain(candidate.components())
        .any(|component| matches!(component, Component::ParentDir))
    {
        return false;
    }
    relative_path_below(&normalize_path(root), &normalize_path(&candidate)).is_some_and(
        |relative| {
            relative
                .extension()
                .is_none_or(|extension| extension != "rs")
        },
    )
}

pub(super) fn file_uris_match(left: &Uri, right: &Uri) -> bool {
    file_uris_match_on(
        left,
        right,
        crate::output::path::host_paths_case_insensitive(),
    )
}

/// [`file_uris_match`] with host case-insensitivity explicit. Windows drive
/// paths always fold case (the drive spelling is host-independent); other
/// paths fold only on a case-insensitive host.
pub(super) fn file_uris_match_on(left: &Uri, right: &Uri, case_insensitive_host: bool) -> bool {
    file_uri_lookup_key_on(left, case_insensitive_host)
        .is_some_and(|key| Some(key) == file_uri_lookup_key_on(right, case_insensitive_host))
}

#[derive(Eq, PartialEq, Ord, PartialOrd)]
pub(super) enum FileUriLookupKey {
    Text(String),
    NonUtf8(PathBuf),
}

pub(super) fn file_uri_lookup_key(uri: &Uri) -> Option<FileUriLookupKey> {
    file_uri_lookup_key_on(uri, crate::output::path::host_paths_case_insensitive())
}

fn file_uri_lookup_key_on(uri: &Uri, case_insensitive_host: bool) -> Option<FileUriLookupKey> {
    if let Some(path) = normalized_file_uri_path(uri) {
        let fold = case_insensitive_host || windows_paths::is_windows_drive_path(&path);
        Some(FileUriLookupKey::Text(path_identity_key_on(
            Path::new(&path),
            false,
            fold,
        )))
    } else {
        non_utf8_path_from_file_uri(uri).map(FileUriLookupKey::NonUtf8)
    }
}

/// Resolve the supported local forms of a file URI (RFC 8089 sections 2-3).
/// An empty authority and `localhost` identify the same local path. Other
/// authorities are unsupported here: never reinterpret a host as a relative
/// path under the workspace, and never perform DNS or network-share discovery.
///
/// This is the single admission authority for the LSP side: workspace-root
/// selection, file identity ([`file_uris_match`]), containment
/// ([`file_uri_is_within_root`]), and the display path kept by
/// `state::document_path` all resolve through it. `None` therefore means "not a
/// local file this server supports", and callers must fail closed rather than
/// re-derive a path from the wire string. [`file_uri_for_path`] is the matching
/// encoder and refuses the paths whose encoding this decoder would reject.
fn normalized_file_uri_path(uri: &Uri) -> Option<String> {
    let path = local_uri_path_component(uri)?;
    // Split URI components before decoding: encoded filename delimiters are
    // literal path data, not a query, fragment, or a second decoding pass.
    let decoded = percent_codec::decode_uri_path(path)?;
    normalize_decoded_uri_path(decoded)
}

/// The still-encoded path of a `file:` URI with a local (empty or `localhost`)
/// authority, no query and no fragment.
fn local_uri_path_component(uri: &Uri) -> Option<&str> {
    let (scheme, rest) = uri.as_str().split_once(':')?;
    if !scheme.eq_ignore_ascii_case("file") || rest.contains(['?', '#']) {
        return None;
    }
    let path = if let Some(authority_path) = rest.strip_prefix("//") {
        let (authority, path) = authority_path.split_at(authority_path.find('/')?);
        if !authority.is_empty() && !authority.eq_ignore_ascii_case("localhost") {
            return None;
        }
        path
    } else if rest.starts_with('/') {
        rest
    } else {
        return None;
    };
    Some(path)
}

fn normalize_decoded_uri_path(mut decoded: String) -> Option<String> {
    // `\` is a separator only on a Windows host; on Unix `a%5Cb.rs` and even
    // `/C:/a%5Cb.rs` are one literal filename and must not alias the slash form.
    // Windows-produced `%5C` URIs are therefore not read on Unix (fails to match
    // rather than aliasing).
    if cfg!(windows) {
        decoded = decoded.replace('\\', "/");
    }
    if decoded.contains('\0') || decoded.starts_with("//") {
        // A doubled leading separator is a UNC/network-share spelling on
        // Windows even when the URI authority is empty or localhost. This
        // local-only decoder must not turn an authority bypass into network
        // filesystem access.
        return None;
    }
    // Checked after percent-decoding and backslash normalization, so
    // `%2e%2e` and `..\` are the same parent segment the saved-content
    // read would follow. `foo..bar` and `..hidden` are filenames.
    if has_parent_directory_segment(&decoded) {
        return None;
    }
    if !cfg!(windows)
        && let Some(rest) = decoded.strip_prefix("/./")
        && windows_paths::is_drive_relative_shape(format!("/{rest}").as_bytes())
    {
        // Emitter disambiguation for a legitimate Unix `x:name` segment.
        return Some(format!("/{rest}"));
    }
    if windows_paths::is_windows_drive_uri_path(&decoded) {
        // `/C:relative` must not become a drive-relative filesystem path.
        if decoded.as_bytes().get(3) != Some(&b'/') {
            return None;
        }
        Some(decoded[1..].to_string())
    } else {
        Some(decoded)
    }
}

/// True when a `/`-separated path has a segment that is exactly `..`.
fn has_parent_directory_segment(path: &str) -> bool {
    path.split('/').any(|segment| segment == "..")
}

/// Collapse `.` and `..` so an emitted URI has no parent segment.
/// Absolute `..` at the root is a no-op: a leading slash stays `/`, and a
/// drive prefix stays on that drive. A relative `..` that escapes the path's
/// own prefix is `None`. An empty relative result is the relative root; the
/// encoder roots that at `/`, matching how relative paths are already
/// published.
pub(super) fn collapse_parent_segments(path: &str) -> Option<String> {
    if !has_parent_directory_segment(path) {
        return Some(path.to_string());
    }
    let bytes = path.as_bytes();
    let (mut collapsed, absolute, body) = if let Some(body) = path.strip_prefix('/') {
        ("/".to_string(), true, body)
    } else if bytes.len() >= 3
        && bytes[0].is_ascii_alphabetic()
        && bytes[1] == b':'
        && bytes[2] == b'/'
    {
        (path[..2].to_string(), true, &path[3..])
    } else {
        (String::new(), false, path)
    };
    let mut stack = Vec::new();
    for segment in body.split('/') {
        if segment.is_empty() || segment == "." {
            continue;
        }
        if segment == ".." {
            if stack.pop().is_none() && !absolute {
                return None;
            }
            continue;
        }
        stack.push(segment);
    }
    if stack.is_empty() {
        if absolute && collapsed.ends_with(':') {
            collapsed.push('/');
        }
        return Some(collapsed);
    }
    if absolute && collapsed.ends_with(':') {
        collapsed.push('/');
    }
    if collapsed.is_empty() || collapsed.ends_with('/') {
        collapsed.push_str(&stack.join("/"));
    } else {
        collapsed.push('/');
        collapsed.push_str(&stack.join("/"));
    }
    Some(collapsed)
}

/// Render a path with forward slashes for LSP display (diagnostic messages,
/// hover text, context packets). Replaces native OS separators so Windows
/// backslash paths display consistently. Previously duplicated as
/// `display_lsp_path` in both `backend.rs` and `diagnostics.rs`.
pub(super) fn display_path(path: &Path) -> String {
    // Display-only: lossy for non-UTF-8, `\` rewritten only on Windows.
    crate::output::path::path_display_lossy(path)
}

/// Resolve a path to an absolute PathBuf, joining to `root` when relative.
/// Previously duplicated as `absolute_context_path` in `backend.rs` and
/// `absolute_path` in `diagnostics.rs` (byte-identical bodies, different names).
pub(super) fn absolute_join(root: &Path, path: &Path) -> PathBuf {
    if path.is_absolute() {
        path.to_path_buf()
    } else {
        root.join(path)
    }
}

/// Byte cap for report artifacts read by the long-running LSP server.
/// Real repo-exposure artifacts for large repositories can reach tens of
/// megabytes; 256 MiB is far above any legitimate artifact while still
/// failing closed on an unbounded input. The cap is enforced while reading
/// (`take(limit + 1)`), not just from metadata, so a file that grows between
/// check and read cannot bypass it. Defined as the CLI's
/// `bounded_input::MAX_CLI_INPUT_BYTES` so the two surfaces cannot drift
/// (#2921, #4480).
pub(super) const MAX_LSP_ARTIFACT_BYTES: u64 = crate::bounded_input::MAX_CLI_INPUT_BYTES;

/// Outcome of a capped artifact read. Callers must distinguish an absent
/// artifact — a normal state for deferred analysis output, where falling back
/// or returning no data is honest — from a present-but-unusable artifact
/// (oversize, unreadable, or non-UTF-8), which requires a typed degradation
/// instead of a silent `None`.
#[derive(Debug, Clone, Eq, PartialEq)]
pub(super) enum CappedArtifactRead {
    Contents(String),
    Missing,
    /// Git tracks the file or could not say whether it does, so it may have
    /// come with the repository instead of a run in this checkout (#17514).
    TrackedByGit,
    Unusable,
}

/// Why a [`CappedArtifactRead::TrackedByGit`] report is not used, and the step
/// that makes the next one count.
pub(super) const TRACKED_REPORT_RECOVERY: &str = "Git tracks this saved report or could not say whether it does, and ripr uses only reports a run in this checkout wrote; run `git rm --cached` on it, then rerun the command that writes it";

/// Read a saved report with a metadata pre-check and a byte cap, failing
/// closed. Follows `read_agent_verify_snapshot`'s shape. The Git question is
/// asked only for a report that is there and readable.
pub(super) fn read_artifact_capped(path: &Path) -> CappedArtifactRead {
    match read_artifact_capped_with_limit(path, MAX_LSP_ARTIFACT_BYTES) {
        CappedArtifactRead::Contents(_)
            if !matches!(crate::git::file_is_tracked(path), Ok(false)) =>
        {
            CappedArtifactRead::TrackedByGit
        }
        read => read,
    }
}

/// `limit` is a parameter so tests can exercise the cap without materializing
/// 256 MiB; production callers use [`read_artifact_capped`]. Reads at most
/// `limit + 1` bytes, so a file that grows concurrently is rejected rather
/// than read in full.
pub(super) fn read_artifact_capped_with_limit(path: &Path, limit: u64) -> CappedArtifactRead {
    // The shared owner refuses anything that is not a regular file (following
    // links) before opening it, so a checkout-supplied FIFO cannot block the
    // sidecar on open (#15275).
    match crate::bounded_input::read_repository_artifact_with_limit(path, limit) {
        Ok(contents) => CappedArtifactRead::Contents(contents),
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => CappedArtifactRead::Missing,
        Err(_) => CappedArtifactRead::Unusable,
    }
}

#[cfg(all(test, unix))]
std::thread_local! {
    static CANONICAL_PROJECTION_COUNT: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

#[cfg(all(test, unix))]
pub(super) fn canonical_projection_count_for_test() -> usize {
    CANONICAL_PROJECTION_COUNT.with(std::cell::Cell::get)
}

/// Canonicalize the longest existing prefix; only a path with no existing
/// ancestor at all stays lexical.
///
/// The tail walk stops at a `..` component, because `file_name` is `None`
/// there. Retrying on the lexically collapsed path lets a missing-tail
/// candidate such as `src/nested/../app.py` still canonicalize through its
/// existing ancestors. Without the retry it fell straight to the lexical form,
/// which never matches a canonical root on Windows (`\\?\` verbatim prefix)
/// or under a symlinked ancestor, and which let `linked/missing/../x.rs`
/// through a symlinked `linked` directory read as contained.
fn canonical_or_normalized(path: &Path) -> PathBuf {
    #[cfg(all(test, unix))]
    CANONICAL_PROJECTION_COUNT.with(|count| count.set(count.get() + 1));
    let normalized = normalize_path(path);
    canonicalize_with_missing_tail(path)
        .or_else(|| canonicalize_with_missing_tail(&normalized))
        .unwrap_or(normalized)
}

fn canonicalize_with_missing_tail(path: &Path) -> Option<PathBuf> {
    let mut current = path.to_path_buf();
    let mut missing = Vec::new();
    loop {
        if let Ok(mut canonical) = current.canonicalize() {
            for component in missing.iter().rev() {
                canonical.push(component);
            }
            return Some(canonical);
        }

        let component = current.file_name()?.to_os_string();
        missing.push(component);
        if !current.pop() {
            return None;
        }
    }
}

pub(super) fn normalize_path(path: &Path) -> PathBuf {
    let mut normalized = PathBuf::new();
    for component in path.components() {
        match component {
            Component::CurDir => {}
            Component::ParentDir => match normalized.components().next_back() {
                Some(Component::Normal(_)) => {
                    normalized.pop();
                }
                // A rooted path never climbs past its root; a relative one
                // keeps the `..` it cannot fold (#19173).
                Some(Component::RootDir | Component::Prefix(_)) => {}
                _ => normalized.push(".."),
            },
            Component::Normal(value) => normalized.push(value),
            Component::RootDir | Component::Prefix(_) => normalized.push(component.as_os_str()),
        }
    }
    normalized
}

fn paths_equal_or_below(root: &Path, candidate: &Path) -> bool {
    paths_equal_or_below_on(
        root,
        candidate,
        crate::output::path::host_paths_case_insensitive(),
    )
}

pub(super) fn paths_equal_or_below_on(
    root: &Path,
    candidate: &Path,
    case_insensitive: bool,
) -> bool {
    if case_insensitive {
        let fold = |path: &Path| {
            path.components()
                .map(|component| {
                    path_identity_key_on(Path::new(component.as_os_str()), false, true)
                })
                .collect::<Vec<_>>()
        };
        let root_components = fold(root);
        let candidate_components = fold(candidate);
        candidate_components.len() >= root_components.len()
            && candidate_components[..root_components.len()] == root_components[..]
    } else {
        candidate == root || candidate.starts_with(root)
    }
}

pub(super) fn encode_uri_path(path: &str) -> String {
    percent_codec::encode_uri_path(path)
}

#[cfg(test)]
mod tests;

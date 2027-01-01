use std::path::{Component, Path, PathBuf};

use crate::output::path::{host_paths_case_insensitive, path_identity_key_on};

/// Equality key for matching a git-spelled [`ChangedFile`](super::ChangedFile)
/// path against a walked or indexed workspace path (#8419).
///
/// Display and `ChangedFile.path` keep git's byte spelling (#7937). This key
/// is membership only: on macOS it folds NFC/NFD through the shared owner
/// [`path_identity_key_on`]; Linux and Windows keep byte-distinct names
/// distinct.
pub(crate) fn diff_path_identity_key(path: &Path) -> String {
    path_identity_key_on(path, cfg!(windows), host_paths_case_insensitive())
}

/// [`diff_path_identity_key`] with host rules explicit so the macOS
/// normalization fold is testable on every host (#8419).
#[cfg(test)]
pub(crate) fn diff_path_identity_key_with(
    path: &Path,
    backslash_is_separator: bool,
    case_insensitive: bool,
    normalization_insensitive: bool,
) -> String {
    crate::output::path::path_identity_key_with(
        path,
        backslash_is_separator,
        case_insensitive,
        normalization_insensitive,
    )
}

/// Deepest accepted diff path, in components. Real repositories sit far below
/// this; a crafted header with tens of thousands of `a/` components made
/// ancestor walks and path comparisons quadratic in time and memory (hang or
/// OOM). The bounded parser refuses such a header explicitly
/// (`diff_path_too_deep`); `confine_to_relative_path` rejects it too so an
/// unbounded caller can never register one.
pub(super) const MAX_DIFF_PATH_COMPONENTS: usize = 256;

/// Whether a path-bearing diff header line is deeper than the bound. A cheap
/// separator count over the raw line: a `diff --git` line carries two paths,
/// so the line allowance is twice the per-path bound plus the side prefixes.
pub(super) fn path_marker_exceeds_depth_bound(raw: &str) -> bool {
    const PREFIXES: [&str; 7] = [
        "--- ",
        "+++ ",
        "diff --git ",
        "rename from ",
        "rename to ",
        "copy from ",
        "copy to ",
    ];
    PREFIXES.iter().any(|prefix| raw.starts_with(prefix))
        && raw.bytes().filter(|byte| *byte == b'/').count() > 2 * MAX_DIFF_PATH_COMPONENTS + 4
}

pub(super) fn parse_new_path_marker(raw: &str) -> Option<PathBuf> {
    let marker = raw.strip_prefix("+++ ")?;
    let path = parse_diff_path_token(marker)?;
    if path.is_dev_null() {
        return None;
    }
    let path = path.without_side_prefix("b/");
    confine_to_relative_path(&path)
}

/// A path token taken as written, with no side prefix stripped.
pub(super) fn parse_unstripped_path(token: &str) -> Option<PathBuf> {
    confine_to_relative_path(&parse_diff_path_token(token)?)
}

/// #20919: the path of a `---`/`+++` pair that names one `a/` or `b/` path on
/// both sides. A prefixed patch spells the old side `a/...` and the new side
/// `b/...`, so such a pair was written without prefixes and the directory is
/// part of the path.
pub(super) fn parse_one_name_marker_pair(old: &str, new: &str) -> Option<PathBuf> {
    let old = old.strip_prefix("--- ")?;
    let new = new.strip_prefix("+++ ")?;
    let path = parse_diff_path_token(new)?;
    let under_side_name = path.as_path().starts_with("a") || path.as_path().starts_with("b");
    if parse_diff_path_token(old)? != path || !under_side_name {
        return None;
    }
    confine_to_relative_path(&path)
}

pub(super) fn is_dev_null_new_path_marker(raw: &str) -> bool {
    raw.strip_prefix("+++ ")
        .and_then(parse_diff_path_token)
        .is_some_and(|path| path.is_dev_null())
}

pub(super) fn parse_git_old_path(raw: &str) -> Option<PathBuf> {
    let marker = raw.strip_prefix("diff --git ")?;
    let path = if marker.starts_with('"') {
        parse_diff_path_token(marker)?
    } else {
        // #7795: git quotes each header path independently under
        // `core.quotePath=true`, so an unquoted old path can be followed by
        // a quoted destination (`a/src/lib.rs "b/src/日本語.rs"`). An
        // unquoted path cannot contain a quote — git would have quoted the
        // whole path — so the quoted destination boundary is unambiguous
        // and must be tried before the unquoted one; the unquoted fallback
        // alone returned no old path and silently dropped the rename.
        let rest = marker.strip_prefix("a/")?;
        let old_path = match rest.split_once(" \"b/") {
            Some((old, _quoted_destination)) => old,
            None => rest.split_once(" b/")?.0,
        };
        parse_diff_path_token(&format!("a/{old_path}"))?
    };
    let path = path.without_side_prefix("a/");
    confine_to_relative_path(&path)
}

/// #15665: the path of a `--no-prefix` binary section. Its header repeats one
/// token (`diff --git src/x.rs src/x.rs`) and its sentinel repeats the same
/// token on both sides; only that exact agreement is read, so a prefixed,
/// mnemonic or custom-prefix section is never respelled here. The token is
/// decoded and confined like every other diff path.
pub(super) fn parse_prefixless_binary_path(header: &str, sentinel: &str) -> Option<PathBuf> {
    let marker = header.trim_end_matches('\r').strip_prefix("diff --git ")?;
    let middle = marker.len() / 2;
    if marker.len() % 2 == 0 || marker.as_bytes().get(middle) != Some(&b' ') {
        return None;
    }
    let (old, new) = (marker.get(..middle)?, marker.get(middle + 1..)?);
    let sentinel = sentinel.trim_end_matches('\r');
    if old != new || sentinel != format!("Binary files {old} and {new} differ") {
        return None;
    }
    confine_to_relative_path(&parse_diff_path_token(old)?)
}

/// Check both identities against the complete header, using rename metadata to
/// locate the boundary when unquoted filenames themselves contain ` b/`.
pub(super) fn git_header_matches_rename(raw: &str, old: &Path, new: &Path) -> bool {
    if [old, new].iter().any(|path| {
        path.components()
            .any(|part| !matches!(part, Component::Normal(_)))
    }) {
        return false;
    }
    let Some(marker) = raw.strip_prefix("diff --git ") else {
        return false;
    };
    let rest = if let Some(after_quote) = marker.strip_prefix('"') {
        let Some(end) = quoted_token_end(marker) else {
            return false;
        };
        let Some(decoded) = parse_diff_path_token(&marker[..end]) else {
            return false;
        };
        if confine_to_relative_path(&decoded.without_side_prefix("a/")).as_deref() != Some(old)
            || !after_quote.starts_with("a/")
        {
            return false;
        }
        &marker[end..]
    } else {
        let Some(unquoted) = marker.strip_prefix("a/") else {
            return false;
        };
        // First prefer the established header parser's confined identity.
        // This preserves e.g. `a/./src/x` paired with `rename from ./src/x`.
        // For an embedded ` b/`, that parser returns only a prefix; in that
        // case use the exact metadata identity to find the real boundary.
        let first_boundary = unquoted.find(" \"b/").or_else(|| unquoted.find(" b/"));
        if let Some(boundary) = first_boundary
            && parse_diff_path_token(&unquoted[..boundary])
                .and_then(|path| confine_to_relative_path(&path))
                .as_deref()
                == Some(old)
        {
            &unquoted[boundary..]
        } else {
            let mut rest = unquoted;
            let mut components = old.components().peekable();
            while let Some(Component::Normal(component)) = components.next() {
                while let Some(tail) = rest.strip_prefix("./") {
                    rest = tail;
                }
                let Some(component) = component.to_str() else {
                    return false;
                };
                let Some(tail) = rest.strip_prefix(component) else {
                    return false;
                };
                rest = tail;
                if components.peek().is_some() {
                    let Some(tail) = rest.strip_prefix('/') else {
                        return false;
                    };
                    rest = tail.trim_start_matches('/');
                }
            }
            rest
        }
    };
    let Some(target) = rest.strip_prefix(' ') else {
        return false;
    };
    let target = target.trim_end_matches('\r');
    let token = if let Some(after_quote) = target.strip_prefix('"') {
        let Some(end) = quoted_token_end(target) else {
            return false;
        };
        if end != target.len() || !after_quote.starts_with("b/") {
            return false;
        }
        target
    } else {
        if !target.starts_with("b/") || target.contains('\t') {
            return false;
        }
        target
    };
    parse_diff_path_token(token)
        .and_then(|path| confine_to_relative_path(&path.without_side_prefix("b/")))
        .as_deref()
        == Some(new)
}

fn quoted_token_end(raw: &str) -> Option<usize> {
    let mut escaped = false;
    for (offset, byte) in raw.as_bytes().iter().enumerate().skip(1) {
        if escaped {
            escaped = false;
        } else if *byte == b'\\' {
            escaped = true;
        } else if *byte == b'"' {
            return Some(offset + 1);
        }
    }
    None
}

pub(super) fn parse_rename_from_path(raw: &str) -> Option<PathBuf> {
    parse_rename_path_marker(raw, "rename from ")
}

pub(super) fn parse_rename_to_path(raw: &str) -> Option<PathBuf> {
    parse_rename_path_marker(raw, "rename to ")
}

pub(super) fn parse_copy_from_path(raw: &str) -> Option<PathBuf> {
    parse_rename_path_marker(raw, "copy from ")
}

pub(super) fn parse_copy_to_path(raw: &str) -> Option<PathBuf> {
    parse_rename_path_marker(raw, "copy to ")
}

fn parse_rename_path_marker(raw: &str, prefix: &str) -> Option<PathBuf> {
    let path = raw.strip_prefix(prefix).and_then(parse_diff_path_token)?;
    confine_to_relative_path(&path)
}

/// Whether `raw` is syntactically a `+++ <path>` new-path marker, regardless
/// of whether the path survives confinement. Boundary detection must treat a
/// confinement-rejected (or `/dev/null`) marker as a file-section boundary:
/// otherwise, in a plain diff with no `diff --git` separators, the rejected
/// marker line and its hunk are consumed as payload of the previous file,
/// mis-attributing attacker-controlled lines to an in-workspace path
/// (#2099 review).
pub(super) fn is_new_path_marker(raw: &str) -> bool {
    let Some(marker) = raw.strip_prefix("+++ ") else {
        return false;
    };
    let trimmed = marker.trim_end_matches('\r');
    let quoted = trimmed.starts_with('"');
    match parse_diff_path_token(marker) {
        // Git leaves spaces unquoted and adds a tab after the path; plain
        // diff producers also use tabs before timestamps. Without either
        // quoting or that delimiter, whitespace can be hunk payload rather
        // than a path. Mirrors parse_old_path_marker; declared hunk spans
        // still take precedence over every marker pair in the stream parser.
        Some(path) => quoted || marker.contains('\t') || path.is_plausible(),
        None => false,
    }
}

/// Lexically confine a parsed diff path to the workspace: keep only `Normal`
/// components and reject the whole path when it contains a parent-directory,
/// root, or prefix component. A crafted diff such as
/// `+++ b/../../../etc/passwd` would otherwise reach `root.join(path)`
/// unconfined and produce a `SourceLocation` that escapes the workspace
/// (#2099). Rejection returns `None`, which the parser treats like
/// `/dev/null`: the file is never registered, so no probe, output record, or
/// snapshot lookup can reference the escaping path. Byte-native raw forms
/// confine through the platform's own path components, so traversal
/// detection is unchanged (#3609).
///
/// The confined path keeps the spelling git itself gave the diff, not the
/// analyzing platform's separator (#7937): git names diff paths with `/` on
/// every host, and re-synthesizing the accepted components with the native
/// separator re-spelled every `ChangedFile.path` (and every probe identity
/// cloned from it) as `src\a.rs` on Windows while fixtures, goldens, sibling
/// producers and POSIX hosts all spell `src/a.rs`. `root.join` and `Path`
/// equality compare components, so the portable spelling reads and matches
/// identically on both hosts.
fn confine_to_relative_path(path: &DecodedPath) -> Option<PathBuf> {
    let mut parts: Vec<&std::ffi::OsStr> = Vec::new();
    for component in path.as_path().components() {
        match component {
            Component::Normal(part) => parts.push(part),
            Component::CurDir => {}
            Component::ParentDir | Component::RootDir | Component::Prefix(_) => return None,
        }
    }
    if parts.is_empty() || parts.len() > MAX_DIFF_PATH_COMPONENTS {
        return None;
    }
    // Unix native separators are `/`, so the platform join already
    // reproduces the diff spelling byte for byte, including the invalid-byte
    // raw form whose identity must stay injective (#3609) — lossy text there
    // would not. Windows re-joins the accepted text segments with the diff's
    // own `/` instead of the native `\`.
    #[cfg(unix)]
    {
        let mut confined = PathBuf::new();
        for part in parts {
            confined.push(part);
        }
        Some(confined)
    }
    #[cfg(windows)]
    {
        Some(PathBuf::from(
            parts
                .iter()
                .map(|part| part.to_string_lossy().into_owned())
                .collect::<Vec<_>>()
                .join("/"),
        ))
    }
}

/// Detect whether `raw` is a syntactically valid `--- <path>` old-path marker.
///
/// Returns `true` for any plausible old-path marker, including paths that
/// would be rejected by `confine_to_relative_path`. This function is a
/// **boundary detector** for the parser — it must recognize `---` lines as
/// file-section boundaries even when the path escapes the workspace, so the
/// parser can clear the current file and prevent payload mis-attribution
/// (#2099).
///
/// The old path is **not** confined here because it is currently discarded
/// (the parser does not build a `SourceLocation` from it). Any future feature
/// that consumes the old path (rename-aware probe, copy detection) MUST call
/// [`confine_to_relative_path`] on the extracted path before joining it to
/// the workspace root. Use [`parse_old_path_for_confinement`] for that
/// purpose (#2402).
pub(super) fn parse_old_path_marker(raw: &str) -> bool {
    let Some(marker) = raw.strip_prefix("--- ") else {
        return false;
    };
    let Some(path) = parse_diff_path_token(marker) else {
        return false;
    };
    if path.is_dev_null() {
        return true;
    }
    // Quoting or a path/metadata tab delimiter admits whitespace. Keep the
    // same boundary admission as the new marker; confinement still owns
    // path acceptance.
    marker.starts_with('"')
        || marker.contains('\t')
        || path.without_side_prefix("a/").is_plausible()
}

/// Extract and confine the old path from a `--- <path>` marker, symmetrically
/// with [`parse_new_path_marker`]. Returns `None` when the path escapes the
/// workspace (traversal, absolute, prefix). Used by the diff parser for
/// deleted-file and submodule confinement of the old-path marker.
pub(super) fn parse_old_path_for_confinement(raw: &str) -> Option<PathBuf> {
    let marker = raw.strip_prefix("--- ")?;
    let path = parse_diff_path_token(marker)?;
    if path.is_dev_null() {
        return None;
    }
    let path = path.without_side_prefix("a/");
    confine_to_relative_path(&path)
}

/// A decoded diff path token, held in the representation that preserves the
/// file's identity.
///
/// The common case is valid UTF-8 text. When the decoded bytes are not valid
/// UTF-8, Unix keeps them byte-native through the OS path type, so a
/// valid-UTF-8 name can never decode onto the same path as an invalid-byte
/// name — decoded identity is injective (#3609). Windows paths are WTF-16
/// and cannot carry raw bytes; there the invalid bytes are rendered as
/// literal octal-residue text instead (a disclosed lossy form, see
/// [`decode_path_bytes`]).
#[derive(Debug, PartialEq, Eq)]
enum DecodedPath {
    Text(String),
    #[cfg(unix)]
    Raw(std::ffi::OsString),
}

impl DecodedPath {
    /// Borrow the value as a native path for lexical confinement and
    /// plausibility checks. Component semantics stay the platform's own: on
    /// Unix a raw form separates on `/` at the byte level; on Windows only
    /// the text form exists and `Path` confinement is unchanged.
    fn as_path(&self) -> &Path {
        match self {
            DecodedPath::Text(text) => Path::new(text),
            #[cfg(unix)]
            DecodedPath::Raw(raw) => Path::new(raw),
        }
    }

    /// `/dev/null` is all-ASCII, so only the text form can equal it; a raw
    /// form always carries a byte that is not valid UTF-8.
    fn is_dev_null(&self) -> bool {
        match self {
            DecodedPath::Text(text) => text == "/dev/null",
            #[cfg(unix)]
            DecodedPath::Raw(_) => false,
        }
    }

    /// Strip git's `a/` or `b/` side prefix when present, byte-exact on both
    /// representations. The ASCII prefixes cannot occur inside a multi-byte
    /// sequence, so the byte-level strip on a raw form is unambiguous.
    fn without_side_prefix(self, prefix: &str) -> DecodedPath {
        match self {
            DecodedPath::Text(text) => match text.strip_prefix(prefix) {
                Some(rest) => DecodedPath::Text(rest.to_string()),
                None => DecodedPath::Text(text),
            },
            #[cfg(unix)]
            DecodedPath::Raw(raw) => {
                use std::os::unix::ffi::OsStrExt;
                match raw.as_bytes().strip_prefix(prefix.as_bytes()) {
                    Some(rest) => {
                        DecodedPath::Raw(std::ffi::OsStr::from_bytes(rest).to_os_string())
                    }
                    None => DecodedPath::Raw(raw),
                }
            }
        }
    }

    /// Whether the decoded token is plausible as an unquoted diff path:
    /// non-empty and free of whitespace. Without quoting or a tab delimiter,
    /// a token with spaces is ambiguous with hunk payload.
    fn is_plausible(&self) -> bool {
        match self {
            DecodedPath::Text(text) => !text.is_empty() && !text.chars().any(char::is_whitespace),
            // A raw form is not valid UTF-8, so it cannot be inspected
            // per-character; whitespace is detected at the byte level.
            // Unicode whitespace encodes without ASCII bytes, so such a name
            // counts as plausible here — erring toward recognizing the
            // `--- `/`+++ ` line as a file-section boundary, which is the
            // fail-safe direction for payload mis-attribution (#2099).
            #[cfg(unix)]
            DecodedPath::Raw(raw) => {
                use std::os::unix::ffi::OsStrExt;
                let bytes = raw.as_bytes();
                !bytes.is_empty() && !bytes.iter().any(|byte| byte.is_ascii_whitespace())
            }
        }
    }
}

/// Native identity of one git path token under `core.quotePath=true`.
///
/// C-quoted tokens decode octal and backslash escapes the same way the
/// unified-diff parser does (#3601, #3609). Unquoted tokens pass through.
pub(crate) fn native_path_from_git_token(raw: &str) -> PathBuf {
    parse_diff_path_token(raw)
        .map(|decoded| decoded.as_path().to_path_buf())
        .unwrap_or_else(|| PathBuf::from(raw.trim().trim_matches('"')))
}

/// Relative workspace paths named on both sides of a `diff --git` header.
pub(crate) fn relative_paths_in_diff_git_header(raw: &str) -> Option<(PathBuf, PathBuf)> {
    let marker = raw.trim_end_matches('\r').strip_prefix("diff --git ")?;
    let (old_token, new_token) = diff_git_header_tokens(marker)?;
    let old = parse_diff_path_token(old_token)
        .and_then(|path| confine_to_relative_path(&path.without_side_prefix("a/")))?;
    let new = parse_diff_path_token(new_token)
        .and_then(|path| confine_to_relative_path(&path.without_side_prefix("b/")))?;
    Some((old, new))
}

fn diff_git_header_tokens(marker: &str) -> Option<(&str, &str)> {
    if marker.starts_with('"') {
        let end = quoted_token_end(marker)?;
        let old = &marker[..end];
        let new = marker[end..].strip_prefix(' ')?.trim_start();
        Some((old, new))
    } else {
        let boundary = marker.find(" b/")?;
        Some((&marker[..boundary], &marker[boundary + 1..]))
    }
}

fn parse_diff_path_token(raw: &str) -> Option<DecodedPath> {
    let raw = raw.trim_end_matches('\r');
    if let Some(quoted) = raw.strip_prefix('"') {
        return parse_c_quoted_path(quoted);
    }

    let token = raw.split_once('\t').map_or(raw, |(path, _metadata)| path);
    // Git leaves trailing filename spaces unquoted. Only the tab separates
    // metadata; whitespace before it is part of the native path identity.
    (!token.is_empty()).then(|| DecodedPath::Text(token.to_string()))
}

fn parse_c_quoted_path(raw: &str) -> Option<DecodedPath> {
    // Decode at the byte level: git's octal escapes carry raw bytes, so
    // mapping each escaped byte to one Unicode scalar would turn a valid
    // UTF-8 name like `caf\303\251.rs` into `cafÃ©.rs` and lose workspace
    // identity (#3601 review). Valid UTF-8 sequences reconstruct their
    // true name; bytes that are not valid UTF-8 stay native in the path
    // type on Unix, so a valid name cannot decode onto an invalid-byte
    // name's identity (#3609).
    let mut bytes = Vec::new();
    let mut chars = raw.chars().peekable();

    while let Some(ch) = chars.next() {
        match ch {
            '"' => return Some(decode_path_bytes(bytes)),
            '\\' => parse_c_escape(&mut chars, &mut bytes),
            _ => {
                let mut buf = [0u8; 4];
                bytes.extend_from_slice(ch.encode_utf8(&mut buf).as_bytes());
            }
        }
    }

    None
}

/// Reconstruct a diff path from decoded bytes. Valid UTF-8 passes through as
/// text. On Unix, bytes that are not valid UTF-8 stay raw in the OS path
/// type: the decoded identity is injective, so the file named with raw byte
/// 0xFF and the file literally named `pricing_\377.rs` decode to distinct
/// paths and cannot merge in the parser's path-keyed map (#3609). Windows
/// paths are WTF-16 and cannot carry raw bytes; there, invalid bytes render
/// as literal octal escapes (`\377`) — distinct per byte and never the
/// U+FFFD replacement character. That text form is a disclosed Windows
/// limitation: a valid-UTF-8 name that literally contains the escape text
/// can still mimic an invalid-byte name on that platform.
fn decode_path_bytes(bytes: Vec<u8>) -> DecodedPath {
    match String::from_utf8(bytes) {
        Ok(text) => DecodedPath::Text(text),
        #[cfg(unix)]
        Err(err) => {
            use std::os::unix::ffi::OsStringExt;
            DecodedPath::Raw(std::ffi::OsString::from_vec(err.into_bytes()))
        }
        #[cfg(not(unix))]
        Err(err) => DecodedPath::Text(octal_residue_text(err.into_bytes())),
    }
}

/// Windows rendering for decoded bytes that are not valid UTF-8: every
/// invalid byte becomes its literal octal escape (`\377`), so distinct
/// bytes stay distinct and no U+FFFD replacement character is produced.
/// The escape text itself remains forgeable by a valid name, which is why
/// Unix decodes through the path type instead (#3609).
#[cfg(not(unix))]
fn octal_residue_text(bytes: Vec<u8>) -> String {
    let mut out = String::with_capacity(bytes.len());
    let mut rest: &[u8] = &bytes;
    while !rest.is_empty() {
        match std::str::from_utf8(rest) {
            Ok(valid) => {
                out.push_str(valid);
                break;
            }
            Err(error) => {
                let valid_up_to = error.valid_up_to();
                if let Ok(valid) = std::str::from_utf8(&rest[..valid_up_to]) {
                    out.push_str(valid);
                }
                let invalid_len = error.error_len().unwrap_or(rest.len() - valid_up_to);
                for byte in &rest[valid_up_to..valid_up_to + invalid_len] {
                    push_octal_residue(&mut out, *byte);
                }
                rest = &rest[valid_up_to + invalid_len..];
            }
        }
    }
    out
}

#[cfg(not(unix))]
fn push_octal_residue(out: &mut String, byte: u8) {
    out.push('\\');
    out.push((b'0' + byte / 64) as char);
    out.push((b'0' + (byte / 8) % 8) as char);
    out.push((b'0' + byte % 8) as char);
}

fn parse_c_escape<I>(chars: &mut std::iter::Peekable<I>, bytes: &mut Vec<u8>)
where
    I: Iterator<Item = char>,
{
    let Some(ch) = chars.next() else {
        bytes.push(b'\\');
        return;
    };

    match ch {
        'a' => bytes.push(0x07),
        'b' => bytes.push(0x08),
        'v' => bytes.push(0x0b),
        'f' => bytes.push(0x0c),
        'n' => bytes.push(b'\n'),
        'r' => bytes.push(b'\r'),
        't' => bytes.push(b'\t'),
        '\\' => bytes.push(b'\\'),
        '"' => bytes.push(b'"'),
        '0'..='7' => bytes.push(parse_octal_escape(ch, chars)),
        other => {
            let mut buf = [0u8; 4];
            bytes.extend_from_slice(other.encode_utf8(&mut buf).as_bytes());
        }
    }
}

fn parse_octal_escape<I>(first: char, chars: &mut std::iter::Peekable<I>) -> u8
where
    I: Iterator<Item = char>,
{
    let mut value = first.to_digit(8).unwrap_or(0);

    for _ in 0..2 {
        let Some(next) = chars.peek().copied() else {
            break;
        };
        let Some(digit) = next.to_digit(8) else {
            break;
        };
        let _ = chars.next();
        value = value.saturating_mul(8).saturating_add(digit);
    }

    // git emits three octal digits per raw byte, so the value fits u8;
    // clamp out-of-range forms instead of widening to a Unicode scalar.
    u8::try_from(value).unwrap_or(0)
}

/// Repository-relative roots whose contents are ripr's own artifacts
/// (#8751). The default `target/ripr` always counts. A relocated seam-cache
/// base (`RIPR_CACHE_DIR`, passed as `cache_base`) and a configured
/// `[perl].cache_dir` add their roots only when the writer's resolved path
/// stays anchored inside the repository; absolute bases outside the root and
/// bases that traverse above it are refused, because diff paths are
/// repository-relative and ripr cannot exclude — and doctor must not probe —
/// a location it cannot anchor at the root.
///
/// The two relocated writers scope differently, matching what each writer
/// actually owns (PR #8901 review, devin #3):
///
/// - The seam-cache base may be pointed at a directory that also holds user
///   content (`RIPR_CACHE_DIR=src`). The writer only ever creates its named
///   layer directories there — `CACHE_LAYER_NAMES`, the same inventory
///   cache maintenance uses — so masking the whole base would erase real
///   source from the diff. Each writer-owned layer directory under the base
///   is an artifact root; the base itself stays user scope.
/// - The Perl facts directory is exclusively ripr-owned by configuration
///   (the writer stages packets directly inside it), so the whole
///   configured directory is the root.
///
/// A root already covered by a broader root (every default writer location
/// lives under `target/ripr`) is not listed twice.
pub(crate) fn ripr_artifact_roots(
    root: &Path,
    cache_base: &Path,
    perl_cache_dir: Option<&Path>,
) -> Vec<PathBuf> {
    let mut roots = vec![PathBuf::from("target").join("ripr")];
    let push_root = |roots: &mut Vec<PathBuf>, candidate: PathBuf| {
        if roots.iter().any(|existing| candidate.starts_with(existing)) {
            return;
        }
        roots.retain(|existing| !existing.starts_with(&candidate));
        roots.push(candidate);
    };
    if let Some(relative) = anchored_at_root(root, cache_base) {
        for layer in crate::analysis::seam_cache::cache_layer_names() {
            push_root(&mut roots, relative.join(layer));
        }
    }
    if let Some(configured) = perl_cache_dir
        && let Some(relative) = anchored_at_root(root, &root.join(configured))
    {
        push_root(&mut roots, relative);
    }
    roots
}

/// Anchor a writer's resolved path at the repository root, returning the
/// repository-relative form, or `None` when it cannot be anchored: the root
/// itself, a base outside the root, or any parent-traversing remainder.
/// Relative roots and relative bases are both process-working-directory
/// relative — the writers join the root to the default base and use an env
/// base verbatim — so both sides are absolutized against the current
/// directory before the lexical strip.
fn anchored_at_root(root: &Path, path: &Path) -> Option<PathBuf> {
    let absolutize = |candidate: &Path| -> Option<PathBuf> {
        if candidate.is_absolute() {
            Some(lexical_normalize(candidate))
        } else {
            Some(lexical_normalize(
                &std::env::current_dir().ok()?.join(candidate),
            ))
        }
    };
    let root_abs = absolutize(root)?;
    let path_abs = absolutize(path)?;
    let relative = path_abs.strip_prefix(&root_abs).ok()?;
    if relative.as_os_str().is_empty()
        || relative
            .components()
            .any(|component| !matches!(component, Component::Normal(_)))
    {
        return None;
    }
    Some(relative.to_path_buf())
}

/// Fold `.` components out and resolve `..` lexically, without touching the
/// filesystem. A `..` that would escape the front is kept verbatim so the
/// caller's component check rejects it.
fn lexical_normalize(path: &Path) -> PathBuf {
    let mut out = PathBuf::new();
    for component in path.components() {
        match component {
            Component::CurDir => {}
            Component::ParentDir => {
                // `Path::file_name` is `None` for a trailing `..`, so test the
                // last component: a retained leading `..` must not be popped
                // by the next one (#19173).
                if matches!(out.components().next_back(), Some(Component::Normal(_))) {
                    out.pop();
                } else {
                    out.push("..");
                }
            }
            other => out.push(other.as_os_str()),
        }
    }
    out
}

/// The forward-slash pathspec form of an artifact root, for git probes and
/// warnings. Diff and git both spell repository paths with `/`.
pub(crate) fn artifact_root_pathspec(root: &Path) -> String {
    root.components()
        .map(|component| component.as_os_str().to_string_lossy())
        .collect::<Vec<_>>()
        .join("/")
}

/// A root-anchored, directory-only Gitignore rule for one literal artifact
/// root. Gitignore escaping is separate from shell quoting and Git pathspec
/// mode: the latter is unsupported by `check-ignore` and does not escape rules.
pub(crate) fn artifact_root_gitignore_entry(root: &Path) -> String {
    let mut entry = String::from("/");
    for ch in artifact_root_pathspec(root).chars() {
        if matches!(ch, '\\' | '*' | '?' | '[' | ']') {
            entry.push('\\');
        }
        entry.push(ch);
    }
    entry.push('/');
    entry
}

/// The untrack command printed to the user, bound to the selected root:
/// pasted from another directory, a bare `git rm --cached` would untrack
/// files in whatever repository the shell happens to be in (#8301 review).
/// The default `.` root keeps the short form. The command pins the global
/// `--literal-pathspecs` switch and passes each root PLAIN: shell quoting
/// only protects the argument from the shell, while git pathspec magic
/// (`*`, `?`, `[`) would otherwise wildcard-match a configured root like
/// `build/cache*` against `build/cache1` (PR #8901 review, graphite
/// finding) — and the earlier glob-escaped form (`build/cache\*`) does not
/// match the literal-star directory's indexed descendants at all (verified
/// against git 2.47; the escaped form fails both with and without
/// `--literal-pathspecs`). Plain roots under `--literal-pathspecs` match
/// literal-star directories and glob-free roots alike.
///
/// One builder for every surface that names the cure — doctor's tracking
/// fact, the first-`check` ignore note, and the tracked-cache-base advisory
/// (#12432) — so one condition carries one wording and a binding fix lands
/// everywhere at once.
pub(crate) fn untrack_artifacts_command(root: &Path, artifact_roots: &[PathBuf]) -> String {
    let pathspecs = artifact_roots
        .iter()
        .map(|root| crate::agent::loop_commands::shell_arg(&artifact_root_pathspec(root)))
        .collect::<Vec<_>>()
        .join(" ");
    if root == Path::new(".") {
        format!("git --literal-pathspecs rm --cached -r -- {pathspecs}")
    } else {
        format!(
            "git -C {} --literal-pathspecs rm --cached -r -- {pathspecs}",
            crate::agent::loop_commands::shell_arg(&crate::output::path::human_path(root))
        )
    }
}

/// Whether a repository-relative diff path names content under one of
/// ripr's own artifact roots (#7663, relocated bases #8751). Python
/// `.gitignore` templates do not cover `target/`, so a routine `git add -A`
/// can commit ripr's reports and caches; once committed, the next analysis
/// would count ripr's own output as changed user scope. Tool artifacts are
/// not user source at any position of the diff, so the pipeline excludes
/// them from changed-scope accounting even when tracked. Matching anchors at
/// the repository-relative start: a hand-written `target/ripr` directory at
/// any other depth is not an artifact path. Separator handling is the
/// platform's own (`Path::starts_with` is component-wise): on Windows both
/// `/` and `\` forms match; on Unix only the `/` form does, because a
/// backslash there is an ordinary filename character — so a Unix path whose
/// directory literally contains a backslash (`target\ripr/user.rs`) stays
/// one component and is NOT an artifact path.
pub(crate) fn is_ripr_artifact_path_under(path: &Path, roots: &[PathBuf]) -> bool {
    roots.iter().any(|root| path.starts_with(root))
}

#[cfg(test)]
mod tests;

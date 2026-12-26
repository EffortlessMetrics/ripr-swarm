//! Bounded reads for user-named CLI inputs (#4480).
//!
//! The CLI reads `--diff`, `--diff -` (stdin), JSON artifact flags such as
//! `outcome --before/--after`, `--suppression-policy`, and `ripr.toml` fully
//! into memory. An unbounded `read_to_string` on a character device
//! (`--diff /dev/zero`) or an accidentally huge file (a multi-GB log passed as
//! `--diff`) grows memory until the process is terminated instead of failing.
//!
//! These helpers are drop-in replacements for `std::fs::read_to_string` /
//! `std::fs::read` and return `std::io::Result`, so every call site keeps its
//! existing error wording (which names the flag or path) and its exit class:
//! the CLI maps a returned `Err(String)` to exit 2 (docs/EXIT_CODES.md).
//!
//! The bound is enforced while reading (`take(limit + 1)`), not from
//! metadata: a character device or FIFO reports length 0, and a file that
//! grows between a metadata check and the read would bypass a pre-check.
//! Non-regular files are deliberately not refused: `--diff <(git diff ...)`
//! passes a FIFO, and stdin (`-`) is a pipe; both are legitimate and are
//! bounded by the same cap instead.
//! Fixed-path reads of checkout-supplied artifacts (`read_metadata_toml`,
//! `read_repository_artifact`) are the exception: nothing legitimate puts a
//! FIFO or device there, so they refuse non-regular files (#15275).
//! A user-named input that has no legitimate FIFO form uses
//! `read_regular_input`, `read_regular_artifact_text` or
//! `read_regular_bytes` instead: it refuses a FIFO, device or socket before
//! opening it, so the command answers with the cause instead of waiting for
//! a writer that never comes. #19227 moved the artifact flags it covers to
//! these readers; other user-named reads still use the unchecked readers
//! until they are converted. The `--diff` family keeps the FIFO form,
//! because a process substitution is a FIFO by design.

use std::io::Read;
use std::path::Path;

/// Byte cap for a single user-named CLI input.
///
/// Real diffs and repo-exposure artifacts for large repositories reach tens of
/// megabytes; 256 MiB is far above any legitimate input while still failing
/// closed on an unbounded one. It matches the LSP's `MAX_LSP_ARTIFACT_BYTES`
/// and the CLI's `MAX_AGENT_VERIFY_SNAPSHOT_BYTES` (#2921), so the same file
/// is accepted or refused consistently across surfaces.
pub(crate) const MAX_CLI_INPUT_BYTES: u64 = 256 * 1024 * 1024;

/// Bounded replacement for `std::fs::read_to_string` on a user-named input.
pub(crate) fn read_to_string(path: impl AsRef<Path>) -> std::io::Result<String> {
    read_to_string_with_limit(path, MAX_CLI_INPUT_BYTES)
}

/// Bounded read of a user-named input that has to be a regular file.
///
/// The readers that admit a FIFO do so for `--diff <(git diff ...)`, where a
/// process substitution is a FIFO by design. A user-named input with no such
/// form uses this one instead: it refuses anything that is not a regular file
/// before opening it, because a FIFO opened for reading blocks until a
/// writer appears, so the command would wait forever without an answer. The
/// refusal names the cause and the fix.
pub(crate) fn read_regular_input(path: impl AsRef<Path>) -> std::io::Result<String> {
    let path = path.as_ref();
    refuse_non_regular(path)?;
    read_to_string_with_limit(path, MAX_CLI_INPUT_BYTES)
}

/// [`read_regular_input`] for a user-named artifact that a shell redirect may
/// have written, decoding a UTF-16 byte-order mark the way
/// [`read_artifact_text`] does.
pub(crate) fn read_regular_artifact_text(path: impl AsRef<Path>) -> std::io::Result<String> {
    let path = path.as_ref();
    refuse_non_regular(path)?;
    read_artifact_text(path)
}

/// Bounded byte read of a user-named input that has to be a regular file.
///
/// The bytes-once readers that hash the exact input they parsed (a gate
/// decision, a calibration) use this one, so the digest covers the bytes of a
/// regular file and a FIFO is refused instead of blocking the read.
pub(crate) fn read_regular_bytes(path: impl AsRef<Path>) -> std::io::Result<Vec<u8>> {
    let path = path.as_ref();
    refuse_non_regular(path)?;
    read_with_limit(path, MAX_CLI_INPUT_BYTES)
}

/// [`read_regular_artifact_text`] for the caller that hashes the exact bytes
/// it parsed (a gap ledger selector, the PR guidance digest): the digest
/// covers the bytes of a regular file and the decoded text is the same parse
/// the bytes describe, so a FIFO is refused instead of blocking the read.
pub(crate) fn read_regular_artifact_bytes_and_text(
    path: impl AsRef<Path>,
) -> std::io::Result<(Vec<u8>, String)> {
    let path = path.as_ref();
    refuse_non_regular(path)?;
    read_artifact_bytes_and_text(path)
}

/// Refuse a named input that is not a regular file before a caller opens it
/// with a reader that does not check (#19227).
pub(crate) fn refuse_non_regular_input(path: impl AsRef<Path>) -> std::io::Result<()> {
    refuse_non_regular(path.as_ref())
}

/// Refuse a path that is not a regular file, before it is opened.
///
/// `metadata` follows symlinks, so a link to a FIFO or a device is refused
/// too. A directory keeps the shared directory cause, so the message names
/// the mistake instead of the host errno.
fn refuse_non_regular(path: &Path) -> std::io::Result<()> {
    let metadata = std::fs::metadata(path)?;
    if metadata.is_dir() {
        return Err(directory_error());
    }
    if !metadata.is_file() {
        return Err(std::io::Error::new(
            std::io::ErrorKind::InvalidInput,
            "is not a regular file (FIFO, device or socket); pass a regular file",
        ));
    }
    Ok(())
}

/// Byte cap for repository metadata TOML (`ripr.toml`, `Cargo.toml`,
/// `rust-toolchain.toml`) that ripr parses into a `toml` document.
///
/// The `toml` lexer materializes a token vector before parsing, so a file made
/// of newlines needs a few dozen times its own size in memory: a 200 MB
/// `ripr.toml` still under [`MAX_CLI_INPUT_BYTES`] aborted the process on
/// allocation (#11563). Real manifests and configs are kilobytes; 2 MiB leaves
/// generous headroom while bounding the worst case near 60 MB.
pub(crate) const MAX_METADATA_TOML_BYTES: u64 = 2 * 1024 * 1024;

/// Bounded replacement for `std::fs::read_to_string` on repository metadata
/// TOML that a hostile checkout controls.
///
/// Unlike [`read_to_string`] (which deliberately admits FIFOs for
/// `--diff <(git diff)`), this refuses anything that is not a regular file
/// before opening it, so a FIFO planted as `ripr.toml` or `Cargo.toml` cannot
/// block the run forever, and caps the read at [`MAX_METADATA_TOML_BYTES`].
pub(crate) fn read_metadata_toml(path: impl AsRef<Path>) -> std::io::Result<String> {
    read_metadata_toml_with_limit(path, MAX_METADATA_TOML_BYTES)
}

/// Read `relative_path` under `root` as repository metadata TOML, refusing
/// any file that resolves outside the root through a link in the file or a
/// parent directory. A link inside a checkout can point anywhere, so errors
/// name only the configured relative path and the outside file is never read.
/// The canonical path is what is read, and only as a regular file under the
/// metadata TOML cap. A missing file is `Ok(None)`. `what` names the input in
/// messages, for example `suppressions manifest` (#15546).
pub(crate) fn read_root_metadata_toml(
    root: &Path,
    relative_path: &Path,
    what: &str,
) -> Result<Option<String>, String> {
    let path = root.join(relative_path);
    // Only a genuinely missing file is absent: a permission-denied lookup or
    // a link loop reaches the sanitized resolution error below instead.
    if matches!(
        std::fs::metadata(&path),
        Err(err) if err.kind() == std::io::ErrorKind::NotFound
    ) {
        return Ok(None);
    }
    let display = relative_path.display();
    let (root, path) = match (root.canonicalize(), path.canonicalize()) {
        (Ok(root), Ok(path)) => (root, path),
        (Err(err), _) | (_, Err(err)) => {
            return Err(format!(
                "refusing to read {what} {display}: its location cannot be resolved ({}); check that it and its parent directories are readable and not a link loop",
                err.kind()
            ));
        }
    };
    if !path.starts_with(&root) {
        return Err(format!(
            "refusing to read {what} {display}: it resolves outside the repository root; keep it as a regular file inside the repository"
        ));
    }
    read_metadata_toml(&path)
        .map(Some)
        .map_err(|err| {
            format!(
                "failed to read {what} {display}: {err}; keep it as a readable regular file within the size limit"
            )
        })
}

pub(crate) fn read_metadata_toml_with_limit(
    path: impl AsRef<Path>,
    limit: u64,
) -> std::io::Result<String> {
    let path = path.as_ref();
    // `metadata` follows symlinks, so a link to a FIFO or device is refused too.
    let metadata = std::fs::metadata(path)?;
    if metadata.is_dir() {
        return Err(std::io::Error::new(
            std::io::ErrorKind::InvalidInput,
            "is a directory; expected a regular TOML file",
        ));
    }
    if !metadata.is_file() {
        return Err(std::io::Error::new(
            std::io::ErrorKind::InvalidInput,
            "is not a regular file (FIFO, device or socket); ripr reads repository metadata only from regular files",
        ));
    }
    if metadata.len() > limit {
        return Err(metadata_oversize_error(limit));
    }
    let bytes =
        read_reader_with_limit_as(std::fs::File::open(path)?, limit, metadata_oversize_error)?;
    String::from_utf8(bytes).map_err(|err| {
        std::io::Error::new(
            std::io::ErrorKind::InvalidData,
            format!(
                "not UTF-8 text (invalid byte at offset {}); pass a UTF-8 text file",
                err.utf8_error().valid_up_to()
            ),
        )
    })
}

fn read_reader_with_limit_as(
    reader: impl Read,
    limit: u64,
    oversize: fn(u64) -> std::io::Error,
) -> std::io::Result<Vec<u8>> {
    let mut bytes = Vec::new();
    reader
        .take(limit.saturating_add(1))
        .read_to_end(&mut bytes)?;
    if bytes.len() as u64 > limit {
        return Err(oversize(limit));
    }
    Ok(bytes)
}

fn metadata_oversize_error(limit: u64) -> std::io::Error {
    std::io::Error::new(
        std::io::ErrorKind::InvalidData,
        format!(
            "TOML file exceeds the {limit} byte metadata limit ({} MiB); ripr parses repository metadata fully into memory, so split or trim the file",
            limit / (1024 * 1024)
        ),
    )
}

/// Bounded read of a JSON or text artifact at a fixed path inside a checkout
/// (`target/ripr/reports/...`), which the analyzed tree itself can supply,
/// for example as a committed symlink to `/dev/zero`. Like
/// [`read_metadata_toml`] it refuses anything that is not a regular file
/// (following symlinks) before opening it, so a FIFO cannot block an editor
/// session forever, and it caps the read at [`MAX_CLI_INPUT_BYTES`].
pub(crate) fn read_repository_artifact(path: impl AsRef<Path>) -> std::io::Result<String> {
    read_repository_artifact_with_limit(path, MAX_CLI_INPUT_BYTES)
}

pub(crate) fn read_repository_artifact_with_limit(
    path: impl AsRef<Path>,
    limit: u64,
) -> std::io::Result<String> {
    let path = path.as_ref();
    if !std::fs::metadata(path)?.is_file() {
        return Err(std::io::Error::new(
            std::io::ErrorKind::InvalidInput,
            "is not a regular file; ripr reads repository artifacts only from regular files",
        ));
    }
    read_to_string_with_limit(path, limit)
}

/// Bounded byte read of a working-tree file (source or manifest) the
/// analyzed checkout supplies. Like [`read_repository_artifact`] it refuses anything that is
/// not a regular file (following symlinks, so a link to a regular file still
/// reads) before opening it: a FIFO named like a source file would otherwise
/// block `ripr check` forever on `open` (#17443).
pub(crate) fn read_repository_file_bytes(path: impl AsRef<Path>) -> std::io::Result<Vec<u8>> {
    let path = path.as_ref();
    let metadata = std::fs::metadata(path)?;
    if !metadata.is_file() {
        return Err(std::io::Error::new(
            std::io::ErrorKind::InvalidInput,
            "is not a regular file; ripr reads repository files only from regular files",
        ));
    }
    let file = open_within_limit(path, MAX_CLI_INPUT_BYTES)?;
    read_reader_with_size_hint(file, MAX_CLI_INPUT_BYTES, metadata.len())
}

/// The regular file a report path under `root` names, for a reader that
/// prints or summarizes what it finds. The analyzed checkout supplies these
/// paths, so a link at the file itself, or a parent link that resolves outside
/// the root, is refused: following it would print a file from elsewhere on the
/// machine (#17514). `Ok(None)` means no regular file is there. `Err` is a
/// one-line reason that never quotes file content.
pub(crate) fn contained_report_file(
    root: &Path,
    relative: &str,
) -> Result<Option<std::path::PathBuf>, &'static str> {
    let path = root.join(relative);
    let Ok(metadata) = std::fs::symlink_metadata(&path) else {
        return Ok(None);
    };
    if metadata.file_type().is_symlink() {
        return Err("it is a link; delete it, or replace it with a regular file");
    }
    let (Ok(root), Ok(path)) = (root.canonicalize(), path.canonicalize()) else {
        return Err(
            "its location cannot be resolved; check that its parent directories are readable",
        );
    };
    if !path.starts_with(&root) {
        return Err(OUTSIDE_REPORT_DIRECTORY);
    }
    Ok(path.is_file().then_some(path))
}

/// [`contained_report_file`] for a directory the reader lists or looks for.
/// A link that stays inside the root is followed; one that leaves it is
/// refused before anything below it is listed.
pub(crate) fn contained_report_directory(
    root: &Path,
    relative: &str,
) -> Result<Option<std::path::PathBuf>, &'static str> {
    let (Ok(root), Ok(path)) = (root.canonicalize(), root.join(relative).canonicalize()) else {
        return Ok(None);
    };
    if !path.starts_with(&root) {
        return Err(OUTSIDE_REPORT_DIRECTORY);
    }
    Ok(path.is_dir().then_some(path))
}

const OUTSIDE_REPORT_DIRECTORY: &str = "its report directory resolves outside the project; rerun with `target/ripr` as a regular directory inside the repository";

/// Refuse a cache entry or derived report under ripr's own output directory
/// that is a FIFO, device or socket, before a caller opens it (#20526).
///
/// These files are written by ripr, but the directory is ordinary working-tree
/// state: a FIFO planted at an entry's path would block the open until a
/// writer appears, so the command would wait without an answer. Refused here,
/// the entry reads as unusable and the caller recomputes it. A missing path
/// keeps its `NotFound` and a directory is left for the caller's own read to
/// report, so every existing miss and corrupt-entry branch behaves as before.
pub(crate) fn refuse_special_cache_file(path: impl AsRef<Path>) -> std::io::Result<()> {
    let metadata = std::fs::metadata(path.as_ref())?;
    if metadata.is_file() || metadata.is_dir() {
        return Ok(());
    }
    Err(std::io::Error::new(
        std::io::ErrorKind::InvalidInput,
        "is not a regular file (FIFO, device or socket)",
    ))
}

/// `std::fs::read` for a cache entry or derived report, after
/// [`refuse_special_cache_file`].
pub(crate) fn read_cache_file(path: impl AsRef<Path>) -> std::io::Result<Vec<u8>> {
    let path = path.as_ref();
    refuse_special_cache_file(path)?;
    std::fs::read(path)
}

/// [`read_with_limit`] for a cache entry, after [`refuse_special_cache_file`].
pub(crate) fn read_cache_file_with_limit(
    path: impl AsRef<Path>,
    limit: u64,
) -> std::io::Result<Vec<u8>> {
    let path = path.as_ref();
    refuse_special_cache_file(path)?;
    read_with_limit(path, limit)
}

/// `std::fs::File::open` for a cache entry whose caller reads only a prefix,
/// after [`refuse_special_cache_file`].
pub(crate) fn open_cache_file(path: impl AsRef<Path>) -> std::io::Result<std::fs::File> {
    let path = path.as_ref();
    refuse_special_cache_file(path)?;
    std::fs::File::open(path)
}

/// Whether `path` names a regular file without following symlinks. A symlink,
/// FIFO or other non-regular path in an artifact index tree is not credited as
/// present the way a receipts-directory scan treats directory entries.
pub(crate) fn repository_artifact_leaf_is_regular_file(path: &Path) -> bool {
    std::fs::symlink_metadata(path).is_ok_and(|meta| meta.file_type().is_file())
}

/// Decode bytes that open with a UTF-16 byte-order mark. The outer `None`
/// means there is no such mark; the inner `None` means the mark is there but
/// the rest is not complete UTF-16 (an odd byte count or an unpaired
/// surrogate). The decode is exact and the mark is dropped.
///
/// Windows PowerShell 5.1 writes every `>` redirect as UTF-16LE with a mark
/// (#15907, #15936), so a user-made diff or JSON artifact arrives this way.
pub(crate) fn decode_utf16_with_bom(bytes: &[u8]) -> Option<Option<String>> {
    let (payload, little_endian) = match bytes {
        [0xFF, 0xFE, payload @ ..] => (payload, true),
        [0xFE, 0xFF, payload @ ..] => (payload, false),
        _ => return None,
    };
    let (pairs, trailing) = payload.as_chunks::<2>();
    let units = pairs.iter().map(|pair| {
        if little_endian {
            u16::from_le_bytes(*pair)
        } else {
            u16::from_be_bytes(*pair)
        }
    });
    let decoded = char::decode_utf16(units).collect::<Result<String, _>>();
    Some(decoded.ok().filter(|_| trailing.is_empty()))
}

/// Bounded read of a user-named JSON artifact that a shell redirect may have
/// written (`ripr check --format json > check.json`, a gate decision).
///
/// Windows PowerShell 5.1 writes such a file as UTF-16 with a byte-order
/// mark, and its `-Encoding utf8` writes a UTF-8 mark that the JSON parser
/// refuses at column 1 (#15936). Both decode to the same text as the plain
/// UTF-8 file. UTF-16 that cannot be decoded exactly is refused by name.
/// Not for source files: there a mark is content and byte offsets matter.
pub(crate) fn read_artifact_text(path: impl AsRef<Path>) -> std::io::Result<String> {
    decode_artifact_text(&read(path)?)
}

/// [`read_artifact_text`] that also returns the bytes as written, for a
/// caller that hashes the file: the hash covers the bytes, the parse reads
/// the decoded text.
pub(crate) fn read_artifact_bytes_and_text(
    path: impl AsRef<Path>,
) -> std::io::Result<(Vec<u8>, String)> {
    let bytes = read(path)?;
    let text = decode_artifact_text(&bytes)?;
    Ok((bytes, text))
}

/// Decode the bytes of a user-named JSON artifact the way
/// [`read_artifact_text`] does. For a caller that must keep the exact bytes
/// it read (a gate input whose subject hash covers them) and parse the same
/// bytes: the hash stays over the file as written, and the parsed value is a
/// pure function of those bytes.
pub(crate) fn decode_artifact_text(bytes: &[u8]) -> std::io::Result<String> {
    if let Some(decoded) = decode_utf16_with_bom(bytes) {
        return decoded.ok_or_else(|| {
            std::io::Error::new(
                std::io::ErrorKind::InvalidData,
                "the file starts with a UTF-16 byte-order mark but is not complete UTF-16 \
                 text; write it as UTF-8 (in Windows PowerShell 5.1 a `>` redirect writes \
                 UTF-16)",
            )
        });
    }
    let text = std::str::from_utf8(bytes).map_err(|err| {
        std::io::Error::new(
            std::io::ErrorKind::InvalidData,
            format!(
                "not UTF-8 text (invalid byte at offset {}); pass a UTF-8 text file",
                err.valid_up_to()
            ),
        )
    })?;
    Ok(text.strip_prefix('\u{feff}').unwrap_or(text).to_owned())
}

/// Bounded replacement for `std::fs::read` on a user-named input.
pub(crate) fn read(path: impl AsRef<Path>) -> std::io::Result<Vec<u8>> {
    read_with_limit(path, MAX_CLI_INPUT_BYTES)
}

/// Bounded byte read of an already-open stream, for callers that decode
/// non-UTF-8 input themselves (`--diff -`, #4584).
pub(crate) fn read_reader(reader: impl Read) -> std::io::Result<Vec<u8>> {
    read_reader_with_limit(reader, MAX_CLI_INPUT_BYTES)
}

/// `limit` is a parameter so tests can exercise the cap without
/// materializing 256 MiB; production callers use [`read_to_string`].
pub(crate) fn read_to_string_with_limit(
    path: impl AsRef<Path>,
    limit: u64,
) -> std::io::Result<String> {
    read_reader_to_string_with_limit(open_within_limit(path.as_ref(), limit)?, limit)
}

pub(crate) fn read_with_limit(path: impl AsRef<Path>, limit: u64) -> std::io::Result<Vec<u8>> {
    read_reader_with_limit(open_within_limit(path.as_ref(), limit)?, limit)
}

/// Open `path`, rejecting a regular file whose reported length already
/// exceeds `limit` without reading it. This is only a fast path: devices and
/// FIFOs report length 0, so the read itself stays capped.
///
/// A directory is refused with [`directory_error`] instead of the host's
/// read errno, which differs by platform (`Is a directory (os error 21)` on
/// Unix from the read, `Access is denied. (os error 5)` on Windows from the
/// open) and tells the user nothing about what to pass instead.
fn open_within_limit(path: &Path, limit: u64) -> std::io::Result<std::fs::File> {
    let file = match std::fs::File::open(path) {
        Ok(file) => file,
        // Windows refuses to open a directory (`PermissionDenied`): keep
        // that kind for callers that branch on it, and replace only the text.
        Err(err) if path.is_dir() => return Err(directory_error_with_kind(err.kind())),
        Err(err) => return Err(err),
    };
    let metadata = file.metadata()?;
    if metadata.is_dir() {
        return Err(directory_error());
    }
    if metadata.is_file() && metadata.len() > limit {
        return Err(oversize_error(limit));
    }
    Ok(file)
}

/// Plain, platform-independent cause for a directory named where a file
/// belongs. Callers prefix the flag or path, so this names only the cause and
/// the fix. The kind is [`std::io::ErrorKind::IsADirectory`] when the open
/// succeeded (Unix); a failed open keeps the host's kind.
pub(crate) fn directory_error() -> std::io::Error {
    directory_error_with_kind(std::io::ErrorKind::IsADirectory)
}

fn directory_error_with_kind(kind: std::io::ErrorKind) -> std::io::Error {
    std::io::Error::new(kind, "is a directory, not a file; pass the path of a file")
}

pub(crate) fn read_reader_to_string_with_limit(
    reader: impl Read,
    limit: u64,
) -> std::io::Result<String> {
    let bytes = read_reader_with_limit(reader, limit)?;
    // Same wording as `std::fs::read_to_string`, plus the offending offset.
    String::from_utf8(bytes).map_err(|err| {
        std::io::Error::new(
            std::io::ErrorKind::InvalidData,
            format!(
                "not UTF-8 text (invalid byte at offset {}); pass a UTF-8 text file",
                err.utf8_error().valid_up_to()
            ),
        )
    })
}

pub(crate) fn read_reader_with_limit(reader: impl Read, limit: u64) -> std::io::Result<Vec<u8>> {
    read_reader_with_size_hint(reader, limit, 0)
}

fn read_reader_with_size_hint(
    reader: impl Read,
    limit: u64,
    hint: u64,
) -> std::io::Result<Vec<u8>> {
    let mut reader = reader.take(read_cap(limit));
    let mut bytes = Vec::new();
    // A geometrically grown Vec can double again just to probe EOF on a
    // 256 MiB event (#19236). Use an in-budget file size only after a real
    // prefix, leaving room for the probe. The outer take owns the hard cap
    // even if the file has changed since metadata was read.
    const PREFIX: u64 = 64 * 1024;
    if hint > PREFIX && hint <= limit {
        reader.by_ref().take(PREFIX).read_to_end(&mut bytes)?;
        if (bytes.len() as u64) < PREFIX {
            return Ok(bytes);
        }
        if let Ok(additional) = usize::try_from(hint - PREFIX + 1) {
            bytes
                .try_reserve_exact(additional)
                .map_err(std::io::Error::other)?;
        }
    }
    reader.read_to_end(&mut bytes)?;
    if exceeds_limit(bytes.len(), limit) {
        return Err(oversize_error(limit));
    }
    Ok(bytes)
}

/// Portable phrasing for a failed user-named input read (#9851): a missing
/// file reads `not found` in plain words — never a raw `(os error N)` or
/// host-specific `strerror` text — mirroring the sibling `outcome` command's
/// established vocabulary. Other failures keep the OS detail, because no
/// portable phrasing exists for them.
pub(crate) fn read_failure_detail(err: &std::io::Error) -> String {
    if err.kind() == std::io::ErrorKind::NotFound {
        "not found".to_string()
    } else {
        let text = err.to_string();
        // Drop only the host errno token (`(os error N)`); the leading words
        // keep the reason in plain language, and any text after the token
        // (such as the held-file hint, #17912) is kept.
        strip_os_error_token(&text)
    }
}

/// `text` without its ` (os error N)` token, keeping what precedes and
/// follows it.
fn strip_os_error_token(text: &str) -> String {
    let Some(start) = text.find(" (os error ") else {
        return text.to_string();
    };
    let rest = &text[start + 1..];
    match rest.find(')') {
        Some(close) => format!("{}{}", &text[..start], &rest[close + 1..]),
        None => text[..start].to_string(),
    }
}

/// Plain-words reason an explicitly named input path cannot be used, with the
/// imperative next step kept literal. A missing file reads `does not exist`;
/// any other failure keeps the OS reason without the `(os error N)` suffix.
pub(crate) fn unreadable_input_phrase(err: &std::io::Error, next_step: &str) -> String {
    if err.kind() == std::io::ErrorKind::NotFound {
        format!("does not exist; {next_step}")
    } else {
        format!(
            "cannot be read ({}); {next_step}",
            crate::bounded_input::read_failure_detail(err)
        )
    }
}

/// Bounded read of a required user-named input with the shared
/// missing-input diagnostic (#9851): the message names the attempted read
/// and the path (display form, forward slashes), says `not found` in plain
/// words for a missing file, and appends `recovery` — the command that
/// produces the artifact, in the sibling commands' vocabulary — when one
/// exists.
///
/// The input is a file a command wrote and a user names, so it is read
/// through [`read_regular_artifact_text`]: a FIFO at that path would block
/// the read until some other process opened the write end (#19227).
pub(crate) fn read_required_input(
    attempted: &str,
    path: &Path,
    recovery: Option<&str>,
) -> Result<String, String> {
    read_regular_artifact_text(path).map_err(|err| {
        let mut message = format!(
            "{attempted} {} failed: {}",
            crate::output::path::display_path(path),
            read_failure_detail(&err)
        );
        if let Some(recovery) = recovery {
            message.push_str(". ");
            message.push_str(recovery);
        }
        message
    })
}

/// Bytes to read so an over-limit input is detectable: one past `limit`,
/// saturating so `limit == u64::MAX` cannot overflow.
fn read_cap(limit: u64) -> u64 {
    limit.saturating_add(1)
}

/// Whether `read_len` bytes (read under [`read_cap`]) prove the input is over
/// `limit`.
fn exceeds_limit(read_len: usize, limit: u64) -> bool {
    read_len as u64 > limit
}

/// The whole-MiB figure shown in the oversize message, when `limit` is an
/// exact multiple of one MiB.
fn whole_mib(limit: u64) -> Option<u64> {
    const MIB: u64 = 1024 * 1024;
    if limit >= MIB && limit.is_multiple_of(MIB) {
        Some(limit / MIB)
    } else {
        None
    }
}

fn oversize_error(limit: u64) -> std::io::Error {
    let readable = match whole_mib(limit) {
        Some(mib) => format!(" ({mib} MiB)"),
        None => String::new(),
    };
    std::io::Error::new(
        std::io::ErrorKind::InvalidData,
        format!(
            "input exceeds the {limit} byte input limit{readable}; ripr reads file inputs fully into memory, so pass a finite input under the limit (device paths such as /dev/zero never end)"
        ),
    )
}

#[cfg(kani)]
#[path = "bounded_input_kani.rs"]
mod kani_proofs;

#[cfg(test)]
mod tests;

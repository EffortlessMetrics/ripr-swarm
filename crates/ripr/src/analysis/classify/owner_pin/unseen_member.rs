//! #14116: which indexed files an unindexed workspace member may compile.
//!
//! Draft/Fast indexes omit members that are not the changed package or its
//! reverse path-dependents. Such a member is an unseen compilation *target*
//! of the files it mounts through `#[path]` or `include!`: those files are
//! compiled in a crate ripr does not see (the #10149 generated-B case), so
//! they cannot be charged to the one root the index records.
//!
//! The member is read as a whole: every `.rs` file under its directory,
//! except its own `target/`. A file read that way needs no module edge to be
//! seen, so a default-layout `mod name;`, a `#[path]` that stays inside the
//! member, and an `include!` of a member file compile nothing ripr has not
//! read. Each `#[path = "literal"] mod name;` item that resolves outside
//! the member names one *mounted* file, which [`super::TargetRoots`] withholds
//! from placement while every other file keeps it.
//!
//! Anything this reading cannot bound answers `None`, which switches
//! placement off for the whole workspace as before: a symlink (except a
//! `LICENSE` link, see [`link_carries_no_rust`]), a file that is not a regular file, an unreadable or non-UTF-8 file, a member whose
//! read closure passes the file or byte budget (charged before each read), a
//! manifest target outside the member, a non-literal `#[path]`, one on or below an inline module that has its own,
//! `#![path]`, `r#path` or a `cfg_attr`-introduced path, an `include!` that
//! is neither one literal nor build output ([`super::build_output`]) or that
//! leaves the member, and a mounted file that
//! itself declares `mod name;`, `#[path]` or `include!`.

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};

use super::build_output::{BuildOutput, call_text, includes_build_output, may_write_mounts};
use super::{
    ModulePathTarget, RustIndex, cfg_attr_may_introduce_path, mask_comments_and_strings,
    module_path_targets, nested_module_path_literals, own_path_literals,
    source_may_declare_file_module, whole_word_offsets,
};
use crate::analysis::committed_source::{
    canonicalize_at, committed_bytes_at, entry_kind_at, is_file_at, read_dir_at,
};
use crate::analysis::extract::string_literal_spans;

/// The most `.rs` files one unindexed member may hold before its reading
/// fails closed.
const MEMBER_FILES: usize = 8192;

/// The most source bytes one unindexed member may hold before its reading
/// fails closed. Large enough for a generated or test-heavy automation crate,
/// small enough that the read stays a bounded part of one run.
const MEMBER_BYTES: usize = 64 * 1024 * 1024;

/// The largest member `Cargo.toml` read; a larger or non-regular manifest
/// fails closed.
const MANIFEST_BYTES: usize = 1024 * 1024;

/// The indexed files, relative to the workspace root, that some unindexed
/// member may compile into a crate ripr does not see. Empty when no member
/// is unindexed or none mounts a file outside itself. `None` when a member's
/// effect cannot be bounded, so no file may be placed. `output` gathers what
/// the members' sources say about build output.
pub(super) fn unseen_member_mounts(
    index: &RustIndex,
    output: &mut BuildOutput,
) -> Option<BTreeSet<PathBuf>> {
    let Some(root) = index
        .workspace_authority
        .as_ref()
        .map(|authority| authority.root.as_path())
    else {
        return Some(BTreeSet::new());
    };
    let root_canon = root.canonicalize().unwrap_or_else(|_| root.to_path_buf());
    let mut mounted = BTreeSet::new();
    for member_dir in &index.workspace_member_dirs {
        let placed = canonicalize_at(member_dir);
        let member_canon = placed.as_deref().unwrap_or(member_dir);
        let Some(relative) = member_canon
            .strip_prefix(&root_canon)
            .or_else(|_| member_canon.strip_prefix(root))
            .ok()
        else {
            // Outside the workspace, unless its place is not known at all.
            placed.ok()?;
            continue;
        };
        let indexed = index.files().iter().any(|(path, _)| {
            let path = path.as_path();
            let path = path.strip_prefix("./").unwrap_or(path);
            path.starts_with(relative)
        });
        if indexed {
            continue;
        }
        for file in member_mounts(member_canon, output)? {
            // A mount outside the repository is no indexed file.
            if let Ok(relative) = file.strip_prefix(&root_canon) {
                mounted.insert(relative.to_path_buf());
            }
        }
    }
    Some(mounted)
}

/// The canonical files outside `member_dir` (canonical) that the member
/// mounts through a top-level literal `#[path]`, or `None` when its sources
/// cannot be bounded.
fn member_mounts(member_dir: &Path, output: &mut BuildOutput) -> Option<BTreeSet<PathBuf>> {
    member_mounts_within(member_dir, MEMBER_FILES, output)
}

/// Whether a source of the indexed package at `package_dir`, its build
/// script included, may write a mount into its build output. An unreadable
/// package may.
pub(super) fn package_may_write_mounts(package_dir: &Path) -> bool {
    let read = || {
        let mut bytes_read = 0usize;
        for path in member_sources(&package_dir.canonicalize().ok()?, MEMBER_FILES)? {
            if may_write_mounts(&read_bounded(&path, &mut bytes_read)?) {
                return None;
            }
        }
        Some(())
    };
    read().is_none()
}

/// [`member_mounts`] with `file_cap` as the most distinct files it may read.
fn member_mounts_within(
    member_dir: &Path,
    file_cap: usize,
    output: &mut BuildOutput,
) -> Option<BTreeSet<PathBuf>> {
    let roots = manifest_targets(member_dir)?;
    let mut pending = member_sources(member_dir, file_cap)?;
    // A declared root that is not `.rs` was not listed; read it too.
    pending.extend(roots);
    if pending.is_empty() {
        // The member exists and nothing it compiles could be read.
        return None;
    }
    let mut seen = BTreeSet::new();
    let mut mounted = BTreeSet::new();
    let mut included = BTreeSet::new();
    let mut resolving = BTreeSet::new();
    let mut bytes_read = 0usize;
    while let Some(path) = pending.pop() {
        if !seen.insert(path.clone()) {
            continue;
        }
        // The file cap covers the distinct closure read here (listed files,
        // manifest roots, includes, in-member modules and mounts), not only
        // the initial `.rs` walk.
        if seen.len() + mounted.len() > file_cap {
            return None;
        }
        let source = read_bounded(&path, &mut bytes_read)?;
        let reading = file_reading(&path, &source, member_dir)?;
        output.read |= reading.reads_build_output;
        output.writes_mounts = output.writes_mounts || may_write_mounts(&source);
        if reading.resolves_paths {
            resolving.insert(path);
        }
        // An included member file that is not `.rs` was not listed, so it is
        // read here under the same rule.
        included.extend(reading.included.iter().cloned());
        pending.extend(reading.included);
        // So is an in-member `#[path]` module whose file is not `.rs`.
        pending.extend(reading.modules);
        for target in reading.mounted {
            if seen.contains(&target) || mounted.contains(&target) {
                continue;
            }
            if seen.len() + mounted.len() >= file_cap {
                return None;
            }
            let source = read_bounded(&target, &mut bytes_read)?;
            // A mounted file's own `mod name;`, `#[path]` or `include!`
            // resolves beside it, outside the member, into files this
            // reading would have to follow across the workspace.
            if !own_path_literals(&source, false).is_some_and(|literals| literals.is_empty())
                || source_may_declare_file_module(&source)
            {
                return None;
            }
            mounted.insert(target);
        }
    }
    // Pasted text resolves its own `#[path]` and `include!` from the
    // includer's context, which this reading does not follow.
    included.is_disjoint(&resolving).then_some(mounted)
}

/// Every crate target path the member's manifest names (`[lib]`, `[[bin]]`,
/// `[[test]]`, `[[bench]]`, `[[example]]` `path`, and `package.build`),
/// resolved from the member directory. Each must lie inside the member: a
/// target rooted elsewhere compiles another package's file as a crate root.
/// `None` for an escaping target, a non-string path, or an unreadable or
/// unparsable manifest. A target that does not exist compiles nothing.
fn manifest_targets(member_dir: &Path) -> Option<Vec<PathBuf>> {
    let manifest_path = member_dir.join("Cargo.toml");
    match entry_kind_at(&manifest_path) {
        Ok(_) => {}
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Some(Vec::new()),
        Err(_) => return None,
    }
    let manifest = String::from_utf8(read_regular(&manifest_path, MANIFEST_BYTES)?).ok()?;
    let value = toml::from_str::<toml::Value>(&manifest).ok()?;
    let mut declared = Vec::new();
    for key in ["lib", "bin", "test", "bench", "example"] {
        let entries = match value.get(key) {
            Some(toml::Value::Array(entries)) => entries.iter().collect::<Vec<_>>(),
            Some(table @ toml::Value::Table(_)) => vec![table],
            Some(_) => return None,
            None => continue,
        };
        for entry in entries {
            match entry.get("path") {
                Some(toml::Value::String(path)) => declared.push(path.clone()),
                Some(_) => return None,
                None => {}
            }
        }
    }
    match value
        .get("package")
        .and_then(|package| package.get("build"))
    {
        Some(toml::Value::String(path)) => declared.push(path.clone()),
        Some(toml::Value::Boolean(_)) | None => {}
        Some(_) => return None,
    }
    let mut targets = Vec::new();
    for path in declared {
        // Cargo joins the declared path verbatim, whitespace included.
        match canonicalize_at(&member_dir.join(&path)) {
            Ok(target) if target.starts_with(member_dir) => targets.push(target),
            // The overlay restores no lost file of another kind, and a lost
            // directory can hide where a path with `..` leads.
            Err(error)
                if error.kind() == std::io::ErrorKind::NotFound
                    && path.ends_with(".rs")
                    && !path.contains("..") => {}
            _ => return None,
        }
    }
    Some(targets)
}

/// Whether the symlink at `link` leads to a regular file and neither its name
/// nor the file's is a manifest's or a Rust source's (#20685:
/// `idna/LICENSE-MIT -> ../LICENSE-MIT`). The member's targets, modules and
/// includes then reach it only by a path the reading follows on its own.
fn link_carries_no_rust(link: &Path) -> bool {
    use crate::analysis::workspace::names_manifest_or_rust_source;
    link.canonicalize().is_ok_and(|target| {
        target.is_file()
            && !names_manifest_or_rust_source(link)
            && !names_manifest_or_rust_source(&target)
    })
}

/// Every `.rs` file under `directory` with its text, or `None` when one cannot
/// be read or the bounds of [`member_mounts`] are passed.
pub(super) fn sources_below(directory: &Path) -> Option<Vec<(PathBuf, String)>> {
    let mut bytes_read = 0;
    member_sources(directory, MEMBER_FILES)?
        .into_iter()
        .map(|path| {
            let source = read_bounded(&path, &mut bytes_read)?;
            Some((path, source))
        })
        .collect()
}

/// Every `.rs` file under `member_dir`, skipping the member's own `target/`.
/// `None` for a symlink that may carry Rust, an unlistable directory, a `.rs` entry that is not a
/// regular file, or past [`MEMBER_FILES`].
fn member_sources(member_dir: &Path, file_cap: usize) -> Option<Vec<PathBuf>> {
    let mut files = Vec::new();
    let mut directories = vec![member_dir.to_path_buf()];
    while let Some(directory) = directories.pop() {
        for entry in read_dir_at(&directory).ok()? {
            let entry = entry.ok()?;
            let kind = entry.file_type().ok()?;
            let path = entry.path();
            if kind.is_symlink() {
                if link_carries_no_rust(&path) {
                    continue;
                }
                return None;
            }
            if kind.is_dir() {
                // Only the build directory beside the manifest; a caller may
                // hand in a library directory whose `target` is a module
                // (#23446).
                if !(directory == member_dir
                    && entry.file_name() == "target"
                    && is_file_at(&member_dir.join("Cargo.toml")))
                {
                    directories.push(path);
                }
            } else if path.extension().is_some_and(|extension| extension == "rs") {
                if !kind.is_file() {
                    return None;
                }
                files.push(path);
                if files.len() > file_cap {
                    return None;
                }
            }
        }
    }
    Some(files)
}

/// The UTF-8 text of the regular file at `path`, counted against the
/// member's byte budget before it is read: at most the remaining budget plus
/// one byte is consumed from the file, so a file past the budget (or one that
/// grows while it is read) fails closed without its remainder being read. The
/// buffer grows with the bytes consumed; its exact capacity is not bounded
/// here beyond that. A symlink, a
/// directory, a FIFO, a device or any other non-regular file is refused.
fn read_bounded(path: &Path, bytes_read: &mut usize) -> Option<String> {
    let remaining = MEMBER_BYTES.checked_sub(*bytes_read)?;
    let bytes = read_regular(path, remaining)?;
    *bytes_read += bytes.len();
    String::from_utf8(bytes).ok()
}

/// The bytes of the regular file at `path` when it holds at most `limit`
/// bytes. Consumes at most `limit + 1` bytes, so an oversized or growing file
/// is refused without its remainder being read; a non-regular file is
/// refused before open.
fn read_regular(path: &Path, limit: usize) -> Option<Vec<u8>> {
    use std::io::Read;
    if let Some(bytes) = committed_bytes_at(path) {
        return bytes.ok().filter(|bytes| bytes.len() <= limit);
    }
    if !std::fs::symlink_metadata(path).ok()?.file_type().is_file() {
        return None;
    }
    let file = std::fs::File::open(path).ok()?;
    if !file.metadata().ok()?.is_file() {
        return None;
    }
    let mut bytes = Vec::new();
    file.take(u64::try_from(limit).ok()?.checked_add(1)?)
        .read_to_end(&mut bytes)
        .ok()?;
    (bytes.len() <= limit).then_some(bytes)
}

/// What one member file compiles beyond itself.
struct FileReading {
    /// Member files an `include!` pastes in.
    included: Vec<PathBuf>,
    /// Member files a top-level `#[path]` names as modules.
    modules: Vec<PathBuf>,
    /// Files outside the member a top-level `#[path]` mounts.
    mounted: Vec<PathBuf>,
    /// Whether the file names any `#[path]` or `include!` target.
    resolves_paths: bool,
    /// Whether the file includes its package's build output.
    reads_build_output: bool,
}

fn file_reading(path: &Path, source: &str, member_dir: &Path) -> Option<FileReading> {
    let directory = path.parent()?;
    let masked = mask_comments_and_strings(source);
    let compact: String = masked.chars().filter(|ch| !ch.is_whitespace()).collect();
    // Spellings the `#[path` count below cannot see.
    if compact.contains("#![path")
        || compact.contains("r#path")
        || cfg_attr_may_introduce_path(&compact)
    {
        return None;
    }
    let mut included = Vec::new();
    let mut reads_build_output = false;
    for offset in whole_word_offsets(&masked, "include") {
        let after = offset + "include".len();
        if !masked
            .get(after..)
            .is_some_and(|rest| rest.trim_start().starts_with('!'))
        {
            continue;
        }
        let Some(literal) = include_literal(source, &masked, after) else {
            if !includes_build_output(call_text(source, &masked, offset)?) {
                return None;
            }
            reads_build_output = true;
            continue;
        };
        let target = canonicalize_at(&directory.join(literal)).ok()?;
        if !target.starts_with(member_dir) {
            return None;
        }
        included.push(target);
    }
    let attributes = compact.matches("#[path").count();
    let mut modules = Vec::new();
    let mut mounted = Vec::new();
    let resolves_paths = attributes > 0 || !included.is_empty();
    if attributes == 0 {
        return Some(FileReading {
            included,
            modules,
            mounted,
            resolves_paths,
            reads_build_output,
        });
    }
    let mut literals = 0;
    for target in module_path_targets(source)? {
        match target {
            ModulePathTarget::Default => {}
            ModulePathTarget::Unknown => return None,
            ModulePathTarget::Literal(literal) => {
                literals += 1;
                let target = canonicalize_at(&directory.join(literal)).ok()?;
                if !is_file_at(&target) {
                    return None;
                }
                if target.starts_with(member_dir) {
                    modules.push(target);
                } else {
                    mounted.push(target);
                }
            }
        }
    }
    if literals < attributes {
        // Items of inline modules (#23569). The directory those modules own
        // starts at this file's directory where the file is a crate root, a
        // `mod.rs` or itself loaded by `#[path]`, and below its stem
        // otherwise. Every file either reading finds is read.
        let stem = directory.join(path.file_stem()?);
        for (inline, literal) in nested_module_path_literals(source)? {
            literals += 1;
            let mut found = false;
            for base in [directory, stem.as_path()] {
                let target = inline
                    .iter()
                    .fold(base.to_path_buf(), |at, name| at.join(name));
                let Ok(target) = canonicalize_at(&target.join(&literal)) else {
                    continue;
                };
                if !is_file_at(&target) {
                    return None;
                }
                found = true;
                if target.starts_with(member_dir) {
                    modules.push(target);
                } else {
                    mounted.push(target);
                }
            }
            if !found {
                return None;
            }
        }
    }
    // A `#[path` still not accounted for sits on an inline module or another
    // item, whose base directory this reading does not resolve.
    (literals == attributes).then_some(FileReading {
        included,
        modules,
        mounted,
        resolves_paths,
        reads_build_output,
    })
}

/// The one plain string literal of the `include!` whose `!` follows byte
/// `after`: `include!("path")`, `include!["path"]` or `include!{"path"}`.
fn include_literal<'a>(source: &'a str, masked: &str, after: usize) -> Option<&'a str> {
    let rest = masked.get(after..)?;
    let bang = after + rest.find('!')?;
    let rest = masked.get(bang + 1..)?;
    let trimmed = rest.trim_start();
    let open = bang + 1 + (rest.len() - trimmed.len());
    let close = match trimmed.chars().next()? {
        '(' => ')',
        '[' => ']',
        '{' => '}',
        _ => return None,
    };
    let (start, end, raw) = string_literal_spans(source)
        .into_iter()
        .find(|(start, _, _)| *start > open)?;
    if raw || !masked.get(open + 1..start)?.trim().is_empty() {
        return None;
    }
    let literal = source.get(start + 1..end)?;
    if literal.contains('\\') {
        return None;
    }
    let tail = masked.get(end + 1..)?.trim_start();
    let tail = tail.strip_prefix(',').map_or(tail, str::trim_start);
    tail.starts_with(close).then_some(literal)
}

#[cfg(test)]
mod tests;

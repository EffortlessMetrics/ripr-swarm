//! Inventory a marker-free sparse checkout independently of its index and checkout filters.
use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::{Path, PathBuf};

use super::{STAGED_DIRECTORIES, STRIPPED_SOURCE_ROOT, git_bytes, git_raw};

struct Blob<'a> {
    name: &'a str,
    oid: &'a str,
    executable: bool,
    size: u64,
}

fn in_stage_cone(name: &[u8]) -> bool {
    let Some(slash) = name.iter().rposition(|&byte| byte == b'/') else {
        return true; // All root files are selected.
    };
    let parent = &name[..slash];
    // Git tree paths always use '/'. Match whole components, independently of host paths.
    let at_or_below = |path: &[u8], dir: &[u8]| {
        path == dir
            || path
                .strip_prefix(dir)
                .is_some_and(|tail| tail.starts_with(b"/"))
    };
    STAGED_DIRECTORIES.iter().any(|root| {
        let root = root.as_bytes();
        at_or_below(parent, root) || at_or_below(root, parent)
    })
}

/// Verify the manifest, lockfile, both crates and every other selected input. Return the
/// committed product Rust paths for the separate zero-inline-test check.
pub(super) fn verify(stage: &Path, commit: &str) -> Result<Vec<String>, String> {
    let tree = git_bytes(
        stage,
        &[
            "--no-replace-objects",
            "ls-tree",
            "-rlz",
            "--full-tree",
            commit,
        ],
    )?;
    let observed = inventory_checkout(stage, committed_inputs(&tree)?)?;
    verify_unfiltered_hashes(stage, &observed)?;
    Ok(observed
        .into_iter()
        .filter(|(name, _)| {
            Path::new(name).starts_with(STRIPPED_SOURCE_ROOT) && name.ends_with(".rs")
        })
        .map(|(name, _)| name.to_owned())
        .collect())
}

fn committed_inputs(tree: &[u8]) -> Result<BTreeMap<&Path, Blob<'_>>, String> {
    let mut blobs = BTreeMap::new();
    for record in tree.split_inclusive(|&byte| byte == 0) {
        let entry = record
            .strip_suffix(b"\0")
            .ok_or("unterminated Git tree entry")?;
        let tab = entry
            .iter()
            .position(|&byte| byte == b'\t')
            .ok_or("invalid Git tree entry")?;
        let name = &entry[tab + 1..];
        if !in_stage_cone(name) {
            continue;
        }
        let name = std::str::from_utf8(name)
            // The byte-escaped name is the whole diagnostic; the UTF-8 error adds nothing.
            .map_err(|_utf8| format!("selected Git path is not UTF-8: {}", name.escape_ascii()))?;
        let path = Path::new(name);
        let header =
            std::str::from_utf8(&entry[..tab]).map_err(|_utf8| "invalid Git tree header")?;
        let fields: Vec<_> = header.split_ascii_whitespace().collect();
        let [mode @ ("100644" | "100755"), "blob", oid, size] = fields.as_slice() else {
            return Err(format!(
                "unsupported tracked input in clean rehearsal: {header} {name}"
            ));
        };
        let size = size
            .parse()
            .map_err(|e| format!("invalid Git blob size for {name}: {e}"))?;
        if blobs
            .insert(
                path,
                Blob {
                    name,
                    oid,
                    executable: *mode == "100755",
                    size,
                },
            )
            .is_some()
        {
            return Err(format!("duplicate clean stage path: {name}"));
        }
    }
    Ok(blobs)
}

fn inventory_checkout<'a>(
    stage: &Path,
    mut blobs: BTreeMap<&'a Path, Blob<'a>>,
) -> Result<Vec<(&'a str, &'a str)>, String> {
    if !stage_metadata(stage)?.is_dir() {
        return Err("clean rehearsal root must be a directory".into());
    }
    let directories: BTreeSet<_> = blobs
        .keys()
        .flat_map(|&path| path.ancestors().skip(1))
        .collect();
    let mut pending = vec![PathBuf::new()];
    let mut observed = Vec::new();
    while let Some(dir) = pending.pop() {
        let contents = fs::read_dir(stage.join(&dir))
            .map_err(|e| format!("cannot inventory stage directory {}: {e}", dir.display()))?;
        for entry in contents {
            let entry = entry.map_err(|e| format!("cannot inventory stage entry: {e}"))?;
            let relative = dir.join(entry.file_name());
            // Only the checkout's own Git administrative entry is outside the package inputs.
            if relative == Path::new(".git") {
                continue;
            }
            let metadata = stage_metadata(&entry.path())?;
            if metadata.is_dir() && directories.contains(relative.as_path()) {
                pending.push(relative);
                continue;
            }
            let Some(blob) = blobs.remove(relative.as_path()) else {
                return Err(format!(
                    "unexpected clean stage input: {}",
                    relative.display()
                ));
            };
            if !metadata.is_file() {
                return Err(format!(
                    "clean stage input is not a regular file: {}",
                    relative.display()
                ));
            }
            verify_mode(&metadata, blob.executable, &relative)?;
            if metadata.len() != blob.size {
                return Err(format!(
                    "clean stage input size differs from Git: {}",
                    relative.display()
                ));
            }
            observed.push((blob.name, blob.oid));
        }
    }
    if let Some(missing) = blobs.keys().next() {
        return Err(format!("missing clean stage input: {}", missing.display()));
    }

    Ok(observed)
}

fn stage_metadata(path: &Path) -> Result<fs::Metadata, String> {
    let metadata = fs::symlink_metadata(path)
        .map_err(|e| format!("cannot inspect {}: {e}", path.display()))?;
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        const FILE_ATTRIBUTE_REPARSE_POINT: u32 = 0x400;
        if metadata.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT != 0 {
            return Err(format!(
                "unsupported reparse point in clean stage: {}",
                path.display()
            ));
        }
    }
    Ok(metadata)
}

fn verify_unfiltered_hashes(stage: &Path, observed: &[(&str, &str)]) -> Result<(), String> {
    // Git hashes the actual file bytes with this repository's object format. Each invocation
    // returns only a bounded batch of IDs and uses no clean filters or index stat hints.
    for batch in observed.chunks(32) {
        let mut args = vec!["hash-object", "--no-filters", "--"];
        args.extend(batch.iter().map(|&(name, _)| name));
        let output = git_raw(stage, &args)?;
        let mut hashes = output.lines();
        for &(path, oid) in batch {
            if hashes.next() != Some(oid) {
                return Err(format!("clean stage input bytes differ from Git: {path}"));
            }
        }
        if hashes.next().is_some() {
            return Err("unexpected Git hash count for clean stage".into());
        }
    }
    Ok(())
}

#[cfg(unix)]
fn verify_mode(metadata: &fs::Metadata, executable: bool, path: &Path) -> Result<(), String> {
    use std::os::unix::fs::PermissionsExt;
    // Git ordinary blobs and Cargo's deterministic tar mode use the owner's execute bit.
    if (metadata.permissions().mode() & 0o100 != 0) != executable {
        return Err(format!(
            "clean stage executable mode differs from Git: {}",
            path.display()
        ));
    }
    Ok(())
}

#[cfg(windows)]
fn verify_mode(_: &fs::Metadata, executable: bool, path: &Path) -> Result<(), String> {
    // Cargo's deterministic Windows tar mode for regular files is 0644. An admitted
    // executable cannot be represented by this checkout for packaging.
    if executable {
        return Err(format!(
            "unsupported executable input on Windows: {}",
            path.display()
        ));
    }
    Ok(())
}

#[cfg(not(any(unix, windows)))]
fn verify_mode(_: &fs::Metadata, _: bool, _: &Path) -> Result<(), String> {
    Err("unsupported platform for clean rehearsal file modes".into())
}

//! Current-input cache export. Never maintains or deletes the live cache.
use super::{
    CacheLoad, RepoFileFactCache, RepoFileFactCacheKey, RepoSeamCacheKey, RepoSeamFactCache,
    cache_base_dir, codec, resolve_sharded_cache_file,
};
use crate::analysis::seam_inventory::current_cache_keys_at;
use crate::config::load_for_root;
use std::fs::{self, Metadata, OpenOptions};
use std::io::Write;
use std::path::{Path, PathBuf};

/// The version of the `ripr cache export` success report, published as
/// `schemas/ripr/cache-export.schema.json`. It versions this report, not the
/// copied cache layers.
pub(crate) const CACHE_EXPORT_SCHEMA_VERSION: &str = "0.1";

#[derive(Debug, serde::Serialize)]
pub(crate) struct CacheExportReport {
    pub(crate) schema_version: &'static str,
    pub(crate) cache_dir: PathBuf,
    pub(crate) classified_entries: usize,
    pub(crate) file_fact_entries: usize,
    pub(crate) missing_file_facts: usize,
    pub(crate) copied_files: usize,
    /// Encoded regular-file lengths, not allocated filesystem bytes.
    pub(crate) logical_file_bytes: u64,
}

/// Test the exported snapshot against the current logical keys and the exact
/// files named by their selected representations, including referenced shards.
#[cfg(test)]
pub(crate) fn verify_current_export_for_test(root: &Path, output: &Path) -> Result<(), String> {
    use std::collections::BTreeSet;

    fn walk(root: &Path, dir: &Path, found: &mut BTreeSet<PathBuf>) -> Result<(), String> {
        for entry in fs::read_dir(dir).map_err(|error| error.to_string())? {
            let entry = entry.map_err(|error| error.to_string())?;
            let path = entry.path();
            let kind = entry.file_type().map_err(|error| error.to_string())?;
            if kind.is_dir() {
                walk(root, &path, found)?;
            } else if kind.is_file() {
                found.insert(
                    path.strip_prefix(root)
                        .map_err(|error| error.to_string())?
                        .to_path_buf(),
                );
            } else {
                return Err(format!(
                    "unexpected non-file in snapshot: {}",
                    path.display()
                ));
            }
        }
        Ok(())
    }

    let source = cache_base_dir(root);
    let (key, files) = current_cache_keys_at(root, &load_for_root(root)?)?;
    let mut expected = BTreeSet::new();
    // #19043: the classified walk publishes no compact family, so the
    // classified family is the only seam family a current snapshot carries.
    {
        let cache = RepoSeamFactCache::at(root);
        let copied = RepoSeamFactCache::rooted_at(
            relocated(&cache.dir, &source, output)?,
            relocated(&cache.sharded_dir, &source, output)?,
            output.to_path_buf(),
        );
        assert!(
            matches!(
                copied.load_classified_seams_with_fallback(&key)?,
                CacheLoad::Hit(_)
            ),
            "current classified family must load"
        );
        let single = copied.entry_path(&key);
        if single.is_file() {
            expected.insert(
                single
                    .strip_prefix(output)
                    .map_err(|error| error.to_string())?
                    .to_path_buf(),
            );
        } else {
            let path = copied.sharded_manifest_path(&key);
            let manifest = codec::decode_sharded_manifest(
                &fs::read(&path).map_err(|error| error.to_string())?,
            )?;
            assert!(manifest.matches_key(&key));
            manifest.validate_integrity()?;
            for shard in &manifest.shards {
                let path =
                    resolve_sharded_cache_file(&copied.sharded_entry_dir(&key), &shard.file)?;
                expected.insert(
                    path.strip_prefix(output)
                        .map_err(|error| error.to_string())?
                        .to_path_buf(),
                );
            }
            expected.insert(
                path.strip_prefix(output)
                    .map_err(|error| error.to_string())?
                    .to_path_buf(),
            );
        }
    }
    let source_facts = RepoFileFactCache::at(root);
    let copied_facts = RepoFileFactCache {
        dir: relocated(&source_facts.dir, &source, output)?,
        base: output.to_path_buf(),
        unusable_base_reason: std::sync::OnceLock::new(),
        store_dir_escape_reason: std::sync::OnceLock::new(),
    };
    assert_eq!(files.len(), 1, "fixture must contain one current Rust file");
    for file in &files {
        assert!(
            matches!(copied_facts.load_file_facts(file), CacheLoad::Hit(_)),
            "current file fact must load"
        );
        let path = copied_facts.entry_path(file);
        expected.insert(
            path.strip_prefix(output)
                .map_err(|error| error.to_string())?
                .to_path_buf(),
        );
    }
    let mut found = BTreeSet::new();
    walk(output, output, &mut found)?;
    assert_eq!(
        found, expected,
        "snapshot must contain exactly current representations and referenced shards"
    );
    Ok(())
}

/// Refuse aliases before reading or writing. This is a cooperative-filesystem
/// guard, not protection against a hostile concurrent directory replacement.
fn refuse_links(path: &Path) -> Result<(), String> {
    for ancestor in path.ancestors() {
        match fs::symlink_metadata(ancestor) {
            Ok(metadata) if linked(&metadata) => {
                return Err(format!(
                    "cache export refuses linked path {}; replace the link with a real directory or export from a cache path without links",
                    ancestor.display()
                ));
            }
            Ok(_) => {}
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
            Err(error) => return Err(format!("inspect {}: {error}", ancestor.display())),
        }
    }
    Ok(())
}

#[cfg(windows)]
fn linked(metadata: &Metadata) -> bool {
    use std::os::windows::fs::MetadataExt;
    metadata.file_type().is_symlink() || metadata.file_attributes() & 0x400 != 0
}
#[cfg(not(windows))]
fn linked(metadata: &Metadata) -> bool {
    metadata.file_type().is_symlink()
}

fn read_entry(path: &Path) -> Result<Option<Vec<u8>>, String> {
    refuse_links(path)?;
    match fs::symlink_metadata(path) {
        Ok(metadata) if metadata.is_file() => {}
        Ok(_) => {
            return Err(format!(
                "cache export requires regular entry {}; remove the non-file entry from the cache and rerun the export",
                path.display()
            ));
        }
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(error) => return Err(format!("inspect {}: {error}", path.display())),
    }
    fs::read(path)
        .map(Some)
        .map_err(|error| format!("read {}: {error}", path.display()))
}

fn relocated(path: &Path, source: &Path, output: &Path) -> Result<PathBuf, String> {
    let relative = path
        .strip_prefix(source)
        .map_err(|error| format!("cache entry outside source: {error}"))?;
    Ok(output.join(relative))
}

fn copy_bytes(
    path: &Path,
    bytes: &[u8],
    source: &Path,
    report: &mut CacheExportReport,
) -> Result<(), String> {
    let destination = relocated(path, source, &report.cache_dir)?;
    let parent = destination
        .parent()
        .ok_or("cache entry has no parent; report this as a ripr bug with the cache path")?;
    fs::create_dir_all(parent).map_err(|error| format!("create {}: {error}", parent.display()))?;
    let mut file = OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&destination)
        .map_err(|error| format!("create {}: {error}", destination.display()))?;
    file.write_all(bytes)
        .map_err(|error| format!("write {}: {error}", destination.display()))?;
    report.copied_files += 1;
    report.logical_file_bytes = report
        .logical_file_bytes
        .checked_add(u64::try_from(bytes.len()).map_err(|error| error.to_string())?)
        .ok_or("export byte count overflow")?;
    Ok(())
}

/// Copy exactly the representation the ordinary loader would prefer. Validate
/// the copied bytes, never a second read of the live source. This preserves
/// immutable-generation references even if a publisher replaces the manifest.
fn copy_classified(
    cache: &RepoSeamFactCache,
    key: &RepoSeamCacheKey,
    source: &Path,
    report: &mut CacheExportReport,
) -> Result<bool, String> {
    if let Some(bytes) = read_entry(&cache.entry_path(key))? {
        copy_bytes(&cache.entry_path(key), &bytes, source, report)?;
    } else {
        let path = cache.sharded_manifest_path(key);
        let Some(bytes) = read_entry(&path)? else {
            return Ok(false);
        };
        let manifest = codec::decode_sharded_manifest(&bytes)?;
        if !manifest.matches_key(key) {
            return Err("export manifest key mismatch".to_owned());
        }
        manifest.validate_integrity()?;
        for shard in &manifest.shards {
            let path = resolve_sharded_cache_file(&cache.sharded_entry_dir(key), &shard.file)?;
            let bytes = read_entry(&path)?
                .ok_or_else(|| format!("missing export shard {}; regenerate the cache with `ripr check` and rerun the export", path.display()))?;
            copy_bytes(&path, &bytes, source, report)?;
        }
        copy_bytes(&path, &bytes, source, report)?;
    }
    let copied = RepoSeamFactCache::rooted_at(
        relocated(&cache.dir, source, &report.cache_dir)?,
        relocated(&cache.sharded_dir, source, &report.cache_dir)?,
        report.cache_dir.clone(),
    );
    match copied.load_classified_seams_with_fallback(key)? {
        CacheLoad::Hit(_) => {
            report.classified_entries += 1;
            Ok(true)
        }
        CacheLoad::Miss => Err("copied classified entry does not match current key; regenerate the cache with `ripr check` and rerun the export".to_owned()),
        CacheLoad::CorruptIgnored { reason } => {
            Err(format!("invalid copied classified entry: {reason}; regenerate the cache with `ripr check` and rerun the export"))
        }
    }
}

fn export_selected(
    caches: &[RepoSeamFactCache],
    facts: &RepoFileFactCache,
    source: &Path,
    output: &Path,
    key: &RepoSeamCacheKey,
    files: &[RepoFileFactCacheKey],
) -> Result<CacheExportReport, String> {
    // The copies are validated against the output directory, so a source the
    // load path would refuse (Git-tracked entries, #7780) must be refused
    // here or the export launders it into a cache the loader then trusts.
    if let Some(reason) = super::cache_base_untrusted_reason(source) {
        return Err(format!(
            "refusing to export an untrusted cache: {reason}; clear the cache and regenerate it with `ripr check` before exporting"
        ));
    }
    let mut report = CacheExportReport {
        schema_version: CACHE_EXPORT_SCHEMA_VERSION,
        cache_dir: output.to_path_buf(),
        classified_entries: 0,
        file_fact_entries: 0,
        missing_file_facts: 0,
        copied_files: 0,
        logical_file_bytes: 0,
    };
    for cache in caches {
        copy_classified(cache, key, source, &mut report)?;
    }
    if report.classified_entries == 0 {
        return Err("no valid classified cache for current inputs; run `ripr check --format repo-exposure-summary-json` on this root first".to_owned());
    }
    let copied = RepoFileFactCache {
        dir: relocated(&facts.dir, source, output)?,
        base: output.to_path_buf(),
        unusable_base_reason: std::sync::OnceLock::new(),
        store_dir_escape_reason: std::sync::OnceLock::new(),
    };
    for key in files {
        let path = facts.entry_path(key);
        let Some(bytes) = read_entry(&path)? else {
            report.missing_file_facts += 1;
            continue;
        };
        copy_bytes(&path, &bytes, source, &mut report)?;
        match copied.load_file_facts(key) {
            CacheLoad::Hit(_) => report.file_fact_entries += 1,
            CacheLoad::Miss => return Err("copied file fact does not match current key; regenerate the cache with `ripr check` and rerun the export".to_owned()),
            CacheLoad::CorruptIgnored { reason } => {
                return Err(format!("invalid copied file fact: {reason}; regenerate the cache with `ripr check` and rerun the export"));
            }
        }
    }
    Ok(report)
}

/// Name what changed between the export's two key reads, so a refusal says
/// which input moved instead of only that something did (#12421).
fn changed_inputs(
    before: &RepoSeamCacheKey,
    before_files: &[RepoFileFactCacheKey],
    after: &RepoSeamCacheKey,
    after_files: &[RepoFileFactCacheKey],
) -> String {
    let fields = [
        (
            "schema version",
            before.schema_version != after.schema_version,
        ),
        (
            "analyzer version",
            before.analyzer_version != after.analyzer_version,
        ),
        (
            "workspace root",
            before.workspace_root_hash != after.workspace_root_hash,
        ),
        (
            "Rust file contents",
            before.files_content_hash != after.files_content_hash,
        ),
        (
            "cfg features",
            before.cfg_features_hash != after.cfg_features_hash,
        ),
        ("configuration", before.config_hash != after.config_hash),
        (
            "test intent",
            before.test_intent_hash != after.test_intent_hash,
        ),
        (
            "suppressions",
            before.suppressions_hash != after.suppressions_hash,
        ),
        (
            "workspace manifests",
            before.workspace_manifests_hash != after.workspace_manifests_hash,
        ),
        ("lockfiles", before.lockfile_hash != after.lockfile_hash),
        ("toolchain", before.toolchain_hash != after.toolchain_hash),
        ("seam limit", before.seam_limit_key != after.seam_limit_key),
    ];
    let mut changed: Vec<String> = fields
        .iter()
        .filter(|(_, differs)| *differs)
        .map(|(name, _)| (*name).to_owned())
        .collect();
    // Membership only: a content edit to the same paths shows up as "Rust
    // file contents", never as a changed list.
    let before_paths: Vec<&Path> = before_files.iter().map(|key| key.file_path()).collect();
    let after_paths: Vec<&Path> = after_files.iter().map(|key| key.file_path()).collect();
    if before_paths != after_paths {
        changed.push(format!(
            "analyzed file list ({} files, then {})",
            before_files.len(),
            after_files.len()
        ));
    }
    if changed.is_empty() {
        "no individual input differs".to_owned()
    } else {
        format!("changed: {}", changed.join(", "))
    }
}

pub(crate) fn export_current(root: &Path, output: &Path) -> Result<CacheExportReport, String> {
    let metadata = fs::metadata(root).map_err(|error| {
        if error.kind() == std::io::ErrorKind::NotFound {
            format!(
                "cache export root {} not found; pass the workspace root with --root",
                root.display()
            )
        } else {
            format!("inspect export root: {error}")
        }
    })?;
    if !metadata.is_dir() {
        return Err(
            "cache export root must be a directory; pass the workspace root with --root".to_owned(),
        );
    }
    // WorkspaceKeyContext hashes the supplied root spelling. Preserve it;
    // canonical paths below serve only filesystem confinement and relocation.
    let source = cache_base_dir(root);
    refuse_links(&source)?;
    // A missing cache is the expected state before any repo exposure or repo
    // badge analysis has run; name the recovery route in plain words instead
    // of leaking the raw OS errno (#9851), in the vocabulary the empty-cache
    // refusal below already uses.
    let source = fs::canonicalize(&source).map_err(|error| {
        if error.kind() == std::io::ErrorKind::NotFound {
            "source cache not found; run `ripr check --format repo-exposure-summary-json` on this root first".to_owned()
        } else {
            format!("resolve source cache: {error}")
        }
    })?;
    let output = if output.is_absolute() {
        output.to_path_buf()
    } else {
        std::env::current_dir()
            .map_err(|error| error.to_string())?
            .join(output)
    };
    refuse_links(&output)?;
    let parent = output
        .parent()
        .ok_or("export output has no parent; pass an output path inside an existing directory")?;
    let parent = fs::canonicalize(parent).map_err(|error| {
        if error.kind() == std::io::ErrorKind::NotFound {
            format!(
                "cache export --out {}: its parent directory {} does not exist; create that directory first, or pass an --out inside an existing directory",
                shown_path(&output),
                shown_path(parent)
            )
        } else {
            format!(
                "cache export --out {}: could not resolve its parent directory {}: {error}; pass an --out inside a directory you can read",
                shown_path(&output),
                shown_path(parent)
            )
        }
    })?;
    let name = output
        .file_name()
        .ok_or("export output needs a new directory name")?;
    // Refusals name the path as the user gave it (made absolute); the
    // canonical join below can carry a Windows verbatim `\\?\` prefix.
    let requested_output = output.clone();
    let output = parent.join(name);
    if output.starts_with(&source) || source.starts_with(&output) {
        return Err("export output must not overlap source cache; choose an output directory outside the source cache".to_owned());
    }
    let config = load_for_root(root)?;
    let (key, files) = current_cache_keys_at(root, &config)?;
    fs::create_dir(&output).map_err(|error| {
        let shown = shown_path(&requested_output);
        if error.kind() == std::io::ErrorKind::AlreadyExists {
            format!(
                "cache export --out {shown} already exists; --out must name a new directory that does not exist yet, so pass a fresh path (the export never merges into or replaces an existing one)"
            )
        } else {
            format!(
                "cache export could not create --out {shown}: {error}; check you can write to its parent directory, or pass another --out"
            )
        }
    })?;
    let result = (|| {
        let raw_base = cache_base_dir(root);
        let caches = [
            RepoSeamFactCache::at(root),
            RepoSeamFactCache::at_compact_classified(root),
        ]
        .into_iter()
        .map(|cache| {
            Ok(RepoSeamFactCache::rooted_at(
                relocated(&cache.dir, &raw_base, &source)?,
                relocated(&cache.sharded_dir, &raw_base, &source)?,
                source.clone(),
            ))
        })
        .collect::<Result<Vec<_>, String>>()?;
        let facts = RepoFileFactCache::at(root);
        let facts = RepoFileFactCache {
            dir: relocated(&facts.dir, &raw_base, &source)?,
            base: source.clone(),
            unusable_base_reason: std::sync::OnceLock::new(),
            store_dir_escape_reason: std::sync::OnceLock::new(),
        };
        let report = export_selected(&caches, &facts, &source, &output, &key, &files)?;
        let config = load_for_root(root)?;
        let (after_key, after_files) = current_cache_keys_at(root, &config)?;
        if after_key != key || after_files != files {
            return Err(format!(
                "workspace inputs changed during export ({}); retry with a fresh output",
                changed_inputs(&key, &files, &after_key, &after_files)
            ));
        }
        Ok(report)
    })();
    result.map_err(|error| {
        format!(
            "{error}; incomplete owned export retained at {}",
            output.display()
        )
    })
}

/// Path text for export refusals. Analysis owns its own spelling so it never
/// reaches into the output renderers; `/` keeps one separator on every host.
fn shown_path(path: &Path) -> String {
    path.display().to_string().replace('\\', "/")
}

#[cfg(test)]
mod tests;

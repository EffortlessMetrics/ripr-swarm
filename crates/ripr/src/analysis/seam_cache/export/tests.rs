#![cfg(not(ripr_lib_test_skip = "analysis::seam_cache"))]
use super::super::FileFacts;
use super::super::ignore_remove_dir_all;
use super::super::tests::{empty_state, isolated_dir, sample_classified};
use super::*;
use std::collections::BTreeMap;

fn inventory(root: &Path) -> Result<BTreeMap<PathBuf, Vec<u8>>, String> {
    fn walk(root: &Path, dir: &Path, files: &mut BTreeMap<PathBuf, Vec<u8>>) -> Result<(), String> {
        for entry in fs::read_dir(dir).map_err(|error| error.to_string())? {
            let entry = entry.map_err(|error| error.to_string())?;
            let path = entry.path();
            if entry
                .file_type()
                .map_err(|error| error.to_string())?
                .is_dir()
            {
                walk(root, &path, files)?;
            } else {
                files.insert(
                    path.strip_prefix(root)
                        .map_err(|error| error.to_string())?
                        .to_path_buf(),
                    fs::read(&path).map_err(|error| error.to_string())?,
                );
            }
        }
        Ok(())
    }
    let mut files = BTreeMap::new();
    walk(root, root, &mut files)?;
    Ok(files)
}

struct Fixture {
    root: PathBuf,
    source: PathBuf,
    output: PathBuf,
    caches: Vec<RepoSeamFactCache>,
    facts: RepoFileFactCache,
    key: RepoSeamCacheKey,
    file: RepoFileFactCacheKey,
}
impl Fixture {
    fn new(label: &str) -> Result<Self, String> {
        let root = isolated_dir(label);
        let source = root.join("source");
        let output = root.join("export");
        fs::create_dir_all(&output).map_err(|error| error.to_string())?;
        let caches = vec![
            RepoSeamFactCache::at_dir(source.join("full")),
            RepoSeamFactCache::at_dir(source.join("compact")),
        ];
        let facts = RepoFileFactCache::at_dir(source.join("facts"));
        let key = empty_state().cache_key();
        let file = RepoFileFactCacheKey::new(Path::new("src/foo.rs"), b"current");
        for cache in &caches {
            cache.store_classified_seams_with_limit(
                &key,
                &[sample_classified(), sample_classified()],
                None,
                1,
            )?;
        }
        facts.store_file_facts(
            &file,
            &FileFacts {
                path: PathBuf::from("src/foo.rs"),
                ..FileFacts::default()
            },
        )?;
        Ok(Self {
            root,
            source,
            output,
            caches,
            facts,
            key,
            file,
        })
    }
    fn export(&self) -> Result<CacheExportReport, String> {
        export_selected(
            &self.caches,
            &self.facts,
            &self.source,
            &self.output,
            &self.key,
            std::slice::from_ref(&self.file),
        )
    }
}

fn git_init_and_track(root: &Path, track: bool) -> Result<(), String> {
    crate::git::run_git(root, &["init", "-q"]).map_err(|err| format!("git init: {err}"))?;
    if track {
        crate::git::run_git(root, &["add", "-f", "--", "source"])
            .map_err(|err| format!("git add: {err}"))?;
    }
    Ok(())
}

#[test]
fn export_current_missing_cache_names_recovery_route_without_os_errno() -> Result<(), String> {
    // #9851: a root that never ran repo exposure or repo badge analysis
    // has no cache directory yet; the failure must read `not found` in
    // plain words and name the producing analysis, never a raw OS errno.
    let root = isolated_dir("export-current-missing-cache");
    fs::create_dir_all(&root).map_err(|error| error.to_string())?;
    let err = export_current(&root, &root.join("export"))
        .err()
        .ok_or("missing source cache must fail")?;
    ignore_remove_dir_all(&root);
    assert!(err.contains("not found"), "{err}");
    assert!(
        err.contains("run `ripr check --format repo-exposure-summary-json` on this root first"),
        "error should name the recovery route, got: {err}"
    );
    assert!(!err.contains("os error"), "{err}");
    Ok(())
}

#[test]
fn export_current_missing_root_names_the_flag_without_os_errno() -> Result<(), String> {
    let root = isolated_dir("export-current-missing-root");
    ignore_remove_dir_all(&root);
    let err = export_current(&root, &root.join("export"))
        .err()
        .ok_or("a missing root must fail")?;
    assert_eq!(
        err,
        format!(
            "cache export root {} not found; pass the workspace root with --root",
            root.display()
        )
    );
    Ok(())
}

#[test]
fn export_refuses_a_git_tracked_source_cache_and_leaves_no_copies() -> Result<(), String> {
    // #7780: both classified and file-fact entries are in the source, so
    // a refusal proves neither family is copied around the load gate.
    let fixture = Fixture::new("export-tracked-source")?;
    git_init_and_track(&fixture.root, true)?;
    let outcome = fixture.export();
    let copied = inventory(&fixture.output)?;
    ignore_remove_dir_all(&fixture.root);
    match outcome {
        Err(reason) if reason.contains("tracked by Git") => {}
        other => return Err(format!("tracked source must be refused, got {other:?}")),
    }
    if !copied.is_empty() {
        return Err(format!("refused export copied {} files", copied.len()));
    }
    Ok(())
}

#[test]
fn export_keeps_an_untracked_source_cache_inside_a_work_tree() -> Result<(), String> {
    let fixture = Fixture::new("export-untracked-source")?;
    git_init_and_track(&fixture.root, false)?;
    let outcome = fixture.export();
    ignore_remove_dir_all(&fixture.root);
    match outcome {
        Ok(report) if report.classified_entries == 2 && report.file_fact_entries == 1 => Ok(()),
        other => Err(format!("untracked source must export, got {other:?}")),
    }
}

#[test]
fn snapshot_keeps_current_manifest_references_and_file_facts_without_history() -> Result<(), String>
{
    let fixture = Fixture::new("export-references")?;
    let mut historical = fixture.key.clone();
    historical.files_content_hash = "historical".to_owned();
    for cache in &fixture.caches {
        cache.store_classified_seams_with_limit(
            &historical,
            &[sample_classified(), sample_classified()],
            None,
            1,
        )?;
        fs::write(
            cache
                .sharded_entry_dir(&fixture.key)
                .join("unreferenced.json"),
            b"unreferenced",
        )
        .map_err(|error| error.to_string())?;
    }
    let old_file = RepoFileFactCacheKey::new(Path::new("src/foo.rs"), b"historical");
    fixture
        .facts
        .store_file_facts(&old_file, &FileFacts::default())?;
    let before = inventory(&fixture.source)?;
    let report = fixture.export()?;
    assert_eq!(
        (
            report.classified_entries,
            report.file_fact_entries,
            report.missing_file_facts,
            report.copied_files
        ),
        (2, 1, 0, 7)
    );
    assert_eq!(
        inventory(&fixture.source)?,
        before,
        "export must not alter any source bytes or paths"
    );
    let exported = inventory(&fixture.output)?;
    assert!(
        exported
            .keys()
            .all(|path| path.file_name() != Some(std::ffi::OsStr::new("unreferenced.json")))
    );
    for cache in &fixture.caches {
        let copied = RepoSeamFactCache::rooted_at(
            relocated(&cache.dir, &fixture.source, &fixture.output)?,
            relocated(&cache.sharded_dir, &fixture.source, &fixture.output)?,
            fixture.output.clone(),
        );
        assert!(
            matches!(copied.load_classified_seams_with_fallback(&fixture.key)?, CacheLoad::Hit((seams, _, _)) if seams.len() == 2)
        );
        assert!(matches!(
            copied.load_classified_seams_with_fallback(&historical)?,
            CacheLoad::Miss
        ));
    }
    let copied = RepoFileFactCache::at_dir(fixture.output.join("facts"));
    assert!(
        matches!(copied.load_file_facts(&fixture.file), CacheLoad::Hit(facts) if facts.path == Path::new("src/foo.rs"))
    );
    assert!(matches!(copied.load_file_facts(&old_file), CacheLoad::Miss));
    fs::remove_dir_all(fixture.root).map_err(|error| error.to_string())?;
    Ok(())
}

#[test]
fn snapshot_refuses_missing_corrupt_wrong_key_and_escaping_shards() -> Result<(), String> {
    for case in ["missing", "corrupt", "digest", "wrong-key", "escape"] {
        let fixture = Fixture::new(case)?;
        let cache = &fixture.caches[0];
        let manifest_path = cache.sharded_manifest_path(&fixture.key);
        let mut manifest = codec::decode_sharded_manifest(
            &fs::read(&manifest_path).map_err(|error| error.to_string())?,
        )?;
        let shard_path = resolve_sharded_cache_file(
            &cache.sharded_entry_dir(&fixture.key),
            &manifest.shards[0].file,
        )?;
        match case {
            "missing" => fs::remove_file(&shard_path).map_err(|error| error.to_string())?,
            "corrupt" => fs::write(&shard_path, b"{}").map_err(|error| error.to_string())?,
            "digest" => {
                let bytes = fs::read(&manifest_path).map_err(|error| error.to_string())?;
                let mut value: serde_json::Value =
                    serde_json::from_slice(&bytes).map_err(|error| error.to_string())?;
                value["payload_digest"] = serde_json::json!("sha256:invalid");
                fs::write(
                    &manifest_path,
                    serde_json::to_vec(&value).map_err(|error| error.to_string())?,
                )
                .map_err(|error| error.to_string())?;
            }
            "wrong-key" => {
                let mut key = fixture.key.clone();
                key.files_content_hash = "another-input".to_owned();
                cache.store_classified_seams_with_limit(
                    &key,
                    &[sample_classified(), sample_classified()],
                    None,
                    1,
                )?;
                let other = codec::decode_sharded_manifest(
                    &fs::read(cache.sharded_manifest_path(&key))
                        .map_err(|error| error.to_string())?,
                )?;
                let bytes = fs::read(resolve_sharded_cache_file(
                    &cache.sharded_entry_dir(&key),
                    &other.shards[0].file,
                )?)
                .map_err(|error| error.to_string())?;
                fs::write(&shard_path, bytes).map_err(|error| error.to_string())?;
            }
            "escape" => {
                manifest.shards[0].file = "../escape.json".to_owned();
                fs::write(&manifest_path, codec::encode_sharded_manifest(&manifest)?)
                    .map_err(|error| error.to_string())?;
            }
            _ => return Err("unknown fixture case".to_owned()),
        }
        let before = inventory(&fixture.source)?;
        assert!(
            fixture.export().is_err(),
            "{case} must refuse a successful snapshot"
        );
        assert_eq!(inventory(&fixture.source)?, before);
        fs::remove_dir_all(fixture.root).map_err(|error| error.to_string())?;
    }
    Ok(())
}

#[test]
fn snapshot_counts_missing_optional_facts_and_refuses_corrupt_present_facts() -> Result<(), String>
{
    let fixture = Fixture::new("export-file-fact")?;
    fs::remove_file(fixture.facts.entry_path(&fixture.file)).map_err(|error| error.to_string())?;
    let report = fixture.export()?;
    assert_eq!(
        (report.file_fact_entries, report.missing_file_facts),
        (0, 1)
    );
    fs::remove_dir_all(fixture.output.clone()).map_err(|error| error.to_string())?;
    fs::create_dir(&fixture.output).map_err(|error| error.to_string())?;
    fs::write(fixture.facts.entry_path(&fixture.file), b"{}").map_err(|error| error.to_string())?;
    let before = inventory(&fixture.source)?;
    if fixture.export().is_ok() {
        return Err("corrupt present fact unexpectedly exported".to_owned());
    }
    assert_eq!(inventory(&fixture.source)?, before);
    fs::remove_dir_all(fixture.root).map_err(|error| error.to_string())?;
    Ok(())
}

#[test]
fn normalized_source_layout_preserves_relative_and_parent_component_spellings() -> Result<(), String>
{
    let resolved = Path::new("/resolved/cache");
    for base in [
        Path::new("relative/cache"),
        Path::new("/original/sub/../cache"),
    ] {
        let dir = base
            .join("repo-file-facts")
            .join(super::super::FILE_FACT_CACHE_SCHEMA_VERSION);
        assert_eq!(
            relocated(&dir, base, resolved)?,
            resolved
                .join("repo-file-facts")
                .join(super::super::FILE_FACT_CACHE_SCHEMA_VERSION)
        );
    }
    Ok(())
}

#[test]
fn changed_inputs_names_only_the_inputs_that_moved() -> Result<(), String> {
    // The key embeds the process-wide seam limit; hold its mutators so a
    // concurrent pilot test cannot move it between the reads (#12421).
    let _seam_limit_mutators = crate::analysis::seam_inventory::hold_seam_limit_mutators();
    let root = isolated_dir("changed-inputs");
    fs::create_dir_all(root.join("src")).map_err(|error| error.to_string())?;
    fs::write(root.join("src/lib.rs"), "pub fn f() {}\n").map_err(|error| error.to_string())?;
    let config = load_for_root(&root)?;
    let (key, files) = current_cache_keys_at(&root, &config)?;
    assert_eq!(
        changed_inputs(&key, &files, &key, &files),
        "no individual input differs"
    );
    let mut moved = key.clone();
    moved.seam_limit_key = format!("{}-moved", key.seam_limit_key);
    let message = changed_inputs(&key, &files, &moved, &files);
    assert_eq!(message, "changed: seam limit");
    // Same paths, different bytes: the file list did not change.
    fs::write(root.join("src/lib.rs"), "pub fn g() {}\n").map_err(|error| error.to_string())?;
    let (edited_key, edited_files) = current_cache_keys_at(&root, &config)?;
    assert_eq!(
        changed_inputs(&key, &files, &edited_key, &edited_files),
        "changed: Rust file contents"
    );
    let message = changed_inputs(&key, &files, &key, &[]);
    assert!(
        message.starts_with("changed: analyzed file list (1 files, then 0)"),
        "{message}"
    );
    fs::remove_dir_all(root).map_err(|error| error.to_string())?;
    Ok(())
}

#[test]
fn an_export_without_a_classified_entry_names_the_command_that_makes_one() -> Result<(), String> {
    let mut fixture = Fixture::new("export-unclassified")?;
    fixture.key.files_content_hash = "edited since".to_owned();
    let error = fixture
        .export()
        .err()
        .ok_or("file facts alone are not an export")?;
    assert!(
        error.contains("ripr check --format repo-exposure-summary-json"),
        "{error}"
    );
    fs::remove_dir_all(fixture.root).map_err(|error| error.to_string())
}

/// A link inside the cache could make the export copy a file from anywhere.
#[cfg(unix)]
#[test]
fn an_export_refuses_linked_and_non_file_entries() -> Result<(), String> {
    for case in ["linked entry", "linked parent", "directory"] {
        let fixture = Fixture::new("export-links")?;
        let entry = fixture.facts.entry_path(&fixture.file);
        let moved = fixture.root.join("moved");
        let link = |link: &Path| -> Result<(), String> {
            fs::rename(link, &moved).map_err(|error| error.to_string())?;
            std::os::unix::fs::symlink(&moved, link).map_err(|error| error.to_string())
        };
        let refusal = match case {
            "linked entry" => {
                link(&entry)?;
                "refuses linked path"
            }
            "linked parent" => {
                link(entry.parent().ok_or("entry has a parent")?)?;
                "refuses linked path"
            }
            _ => {
                fs::remove_file(&entry).map_err(|error| error.to_string())?;
                fs::create_dir(&entry).map_err(|error| error.to_string())?;
                "requires regular entry"
            }
        };
        let result = fixture.export();
        fs::remove_dir_all(&fixture.root).map_err(|error| error.to_string())?;
        let error = result.err().ok_or(format!("{case}: exported"))?;
        assert!(error.contains(refusal), "{case}: {error}");
    }
    Ok(())
}

#![cfg(not(ripr_lib_test_skip = "analysis::language::python"))]
//! Pins for the persistent per-file Python fact store (#10914): a served
//! envelope restores exactly the facts a fresh extraction produces (less the
//! per-statement list diff mode never reads), reuse is keyed on content, and
//! a damaged entry is never served.

use super::super::{
    AnalysisOptions, ChangedFile, LanguageAdapter, LanguageDiffResult, OraclePolicy, PythonAdapter,
    extract_source_facts,
};
#[cfg(unix)]
use super::super::{FactLookup, stored_or_extracted_facts};
use super::*;
use crate::analysis::diff::ChangedLine;

const PRODUCTION: &str = "import math\nfrom os import path\n\n\ndef area(radius):\n    return math.pi * radius * radius\n\n\nclass Box:\n    def volume(self, side):\n        return side ** 3\n";

/// Two tests whose imports and rebinding facts differ (one imports inside
/// its body), so the interned tables hold more than one value.
const TESTS: &str = "from src.geometry import area\nimport src.geometry as geometry\n\n\ndef test_area():\n    assert area(1) == 3.141592653589793\n\n\ndef test_area_patched(monkeypatch):\n    import math\n    monkeypatch.setattr(geometry, \"area\", lambda radius: 0)\n    assert math.pi > 3\n";

fn unique_tempdir(label: &str) -> Result<PathBuf, String> {
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_err(|err| format!("clock: {err}"))?
        .as_nanos();
    let root = std::env::temp_dir().join(format!(
        "ripr-python-fact-store-{label}-{}-{nanos}",
        std::process::id()
    ));
    std::fs::create_dir_all(&root)
        .map_err(|err| format!("create_dir_all({}): {err}", root.display()))?;
    Ok(root)
}

fn write_file(path: &Path, contents: &str) -> Result<(), String> {
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)
            .map_err(|err| format!("create_dir_all({}): {err}", parent.display()))?;
    }
    std::fs::write(path, contents).map_err(|err| format!("write({}): {err}", path.display()))
}

#[test]
fn stored_facts_restore_every_interned_field() -> Result<(), String> {
    for (file, source) in [
        ("src/geometry.py", PRODUCTION),
        ("tests/test_geometry.py", TESTS),
    ] {
        let facts = extract_source_facts(Path::new(file), source);
        assert!(
            !facts.facts.is_empty(),
            "{file}: the fixture yields statement facts"
        );
        let stored = StoredFacts::from_facts(&facts);
        let bytes = serde_json::to_vec(&stored).map_err(|err| err.to_string())?;
        let decoded: StoredFacts = serde_json::from_slice(&bytes).map_err(|err| err.to_string())?;
        assert_eq!(decoded.into_facts(), Some(served_view(facts)), "{file}");
    }
    let tests = extract_source_facts(Path::new("tests/test_geometry.py"), TESTS);
    assert_eq!(tests.tests.len(), 2);
    let stored = StoredFacts::from_facts(&tests);
    assert_eq!(stored.test_imports.indexes.len(), 2);
    assert_eq!(
        stored.test_imports.values.len(),
        2,
        "a body import gives the second test its own imports"
    );
    assert_eq!(
        stored.test_rebindings.values.len(),
        2,
        "a fixture parameter and a body import give the second test its own rebinding facts"
    );
    assert_eq!(stored.rebinding_modules.indexes.len(), 2);
    assert_eq!(
        stored.rebinding_modules.values.len(),
        1,
        "tests of one module share one set of module-level rebinding lists"
    );
    assert!(
        stored
            .rebinding_modules
            .values
            .iter()
            .all(|lists| lists.module_bound.iter().any(|name| name == "geometry")),
        "the shared lists keep the module's bindings"
    );
    let production = StoredFacts::from_facts(&extract_source_facts(
        Path::new("src/geometry.py"),
        PRODUCTION,
    ));
    assert!(production.owner_imports.indexes.len() > 1);
    assert_eq!(
        production.owner_imports.values.len(),
        1,
        "owners of one file share one import list"
    );
    assert_eq!(
        production.owner_module_objects.values.len(),
        1,
        "owners of one file share one module-object list"
    );
    assert_eq!(production.owner_foreign_writes.values.len(), 1);
    Ok(())
}

/// The names a file with a dynamic writer still shows bound again (#21238) are
/// one stored list, shared by its functions, and survive the store.
#[test]
fn opaque_module_rebound_names_are_stored_once_per_file() -> Result<(), String> {
    let source = "from other import *\n\n\ndef one():\n    return 1\n\n\ndef two():\n    return 2\n\n\none = two\n";
    let facts = extract_source_facts(Path::new("src/names.py"), source);
    let stored = StoredFacts::from_facts(&facts);
    let shown: Vec<_> = stored
        .owner_opaque_rebound_names
        .values
        .iter()
        .filter(|names| !names.is_empty())
        .collect();
    assert_eq!(shown.len(), 1);
    assert!(
        shown
            .iter()
            .all(|names| names.iter().any(|name| name == "one"))
    );
    let bytes = serde_json::to_vec(&stored).map_err(|err| err.to_string())?;
    let decoded: StoredFacts = serde_json::from_slice(&bytes).map_err(|err| err.to_string())?;
    let restored = decoded.into_facts().ok_or("store did not restore")?;
    let sharing = restored
        .owners
        .iter()
        .filter(|owner| {
            owner
                .class_facts
                .opaque_module_rebound_names
                .iter()
                .any(|name| name == "one")
        })
        .count();
    assert_eq!(sharing, 2);
    assert_eq!(restored, served_view(facts));
    Ok(())
}

#[test]
fn module_instances_and_subclasses_survive_store_and_load_once_per_module() -> Result<(), String> {
    let source = "from rules import Target\n\n\nclass Sub(Target):\n    pass\n\n\nSUBJECT = Target()\n\n\ndef test_one():\n    assert SUBJECT.total(1)\n\n\ndef test_two():\n    assert Sub().total(1)\n";
    let facts = extract_source_facts(Path::new("tests/test_rules.py"), source);
    assert_eq!(facts.tests.len(), 2);
    for test in &facts.tests {
        let rebinding = &test.constant_rebinding;
        assert_eq!(
            rebinding
                .module_instances
                .iter()
                .map(|i| (i.name.as_str(), i.callee.as_str()))
                .collect::<Vec<_>>(),
            vec![("SUBJECT", "Target")]
        );
        assert_eq!(
            rebinding
                .module_subclasses
                .iter()
                .map(|c| (c.name.as_str(), c.base.as_str()))
                .collect::<Vec<_>>(),
            vec![("Sub", "Target")]
        );
    }
    let stored = StoredFacts::from_facts(&facts);
    assert!(
        stored.test_rebindings.values.iter().all(|rebinding| {
            rebinding.module_instances.is_empty() && rebinding.module_subclasses.is_empty()
        }),
        "the per-test rebinding does not repeat the module lists"
    );
    assert_eq!(
        stored.rebinding_modules.values.len(),
        1,
        "both tests share one set of module lists"
    );
    let bytes = serde_json::to_vec(&stored).map_err(|err| err.to_string())?;
    let decoded: StoredFacts = serde_json::from_slice(&bytes).map_err(|err| err.to_string())?;
    let restored = decoded.into_facts().ok_or("store did not restore")?;
    assert_eq!(restored, served_view(facts));
    for test in &restored.tests {
        assert_eq!(test.constant_rebinding.module_instances.len(), 1);
        assert_eq!(test.constant_rebinding.module_subclasses.len(), 1);
    }
    Ok(())
}

#[test]
fn module_classes_are_stored_once_and_shared_again_on_load() -> Result<(), String> {
    let source = "class TestFirst:\n    def test_same(self):\n        assert 1\n\nclass TestLast:\n    def test_same(self):\n        assert 2\n";
    let facts = extract_source_facts(Path::new("tests/test_classes.py"), source);
    assert_eq!(facts.tests.len(), 2);
    assert_eq!(facts.tests[0].module_classes.len(), 2);
    let stored = StoredFacts::from_facts(&facts);
    assert_eq!(stored.rebinding_modules.values.len(), 1);
    assert_eq!(stored.rebinding_modules.values[0].module_classes.len(), 2);
    let mut damaged = stored.clone();
    damaged.rebinding_modules.indexes.pop();
    assert!(damaged.into_facts().is_none());
    assert!(
        stored
            .facts
            .tests
            .iter()
            .all(|test| test.module_classes.is_empty())
    );
    let bytes = serde_json::to_vec(&stored).map_err(|err| err.to_string())?;
    let decoded: StoredFacts = serde_json::from_slice(&bytes).map_err(|err| err.to_string())?;
    let restored = decoded.into_facts().ok_or("store did not restore")?;
    assert_eq!(restored, served_view(facts));
    assert!(Arc::ptr_eq(
        &restored.tests[0].module_classes,
        &restored.tests[1].module_classes
    ));
    Ok(())
}

#[test]
fn a_table_that_does_not_cover_its_items_is_refused() {
    let facts = extract_source_facts(Path::new("src/geometry.py"), PRODUCTION);
    let mut stored = StoredFacts::from_facts(&facts);
    stored.owner_imports.indexes.pop();
    assert_eq!(stored.clone().into_facts(), None);
    let mut stored = StoredFacts::from_facts(&facts);
    if let Some(index) = stored.owner_imports.indexes.first_mut() {
        *index = 7;
    }
    assert_eq!(stored.into_facts(), None);
}

#[test]
fn store_serves_by_content_and_never_a_damaged_entry() -> Result<(), String> {
    let root = unique_tempdir("load")?;
    let store = PythonFileFactStore::at(&root);
    let relative = Path::new("src/geometry.py");
    let key = PythonFileFactKey::new(relative, PRODUCTION, &root);
    let facts = extract_source_facts(relative, PRODUCTION);
    let checks = (|| -> Result<(), String> {
        assert!(matches!(store.load(&key), CacheLoad::Miss));
        assert_eq!(store.store(&key, &facts), Ok(true));
        match store.load(&key) {
            CacheLoad::Hit(served) => assert_eq!(served, served_view(facts.clone())),
            _ => return Err("a stored envelope is served".to_string()),
        }
        // Same path, other content: the key moves, so the entry misses.
        let edited = PRODUCTION.replace("radius * radius", "radius ** 2");
        let edited_key = PythonFileFactKey::new(relative, &edited, &root);
        assert!(matches!(store.load(&edited_key), CacheLoad::Miss));
        // One flipped byte is a decode or digest failure, never a hit.
        let entry = store.entry_path(relative, PRODUCTION);
        let mut bytes = std::fs::read(&entry).map_err(|err| err.to_string())?;
        let flip = bytes.len() / 2;
        bytes[flip] = bytes[flip].wrapping_add(1);
        std::fs::write(&entry, &bytes).map_err(|err| err.to_string())?;
        assert!(matches!(
            store.load(&key),
            CacheLoad::CorruptIgnored { .. } | CacheLoad::Miss
        ));
        assert!(!matches!(store.load(&key), CacheLoad::Hit(_)));
        Ok(())
    })();
    let cleanup = std::fs::remove_dir_all(&root);
    checks?;
    cleanup.map_err(|err| err.to_string())
}

// #20594: a fact field can change without a schema bump only because an
// entry another build wrote is never served. The envelope repeats the build
// identity, so an entry with this schema version, this path, this content and
// a valid digest still misses when another build wrote it. The positive
// control stores the same envelope under this build and is served.
#[test]
fn an_entry_from_another_build_is_never_served() -> Result<(), String> {
    let root = unique_tempdir("other-build")?;
    let store = PythonFileFactStore::at(&root);
    let relative = Path::new("src/geometry.py");
    let key = PythonFileFactKey::new(relative, PRODUCTION, &root);
    let facts = extract_source_facts(relative, PRODUCTION);
    let checks = (|| -> Result<(), String> {
        let mut other_build = key.clone();
        other_build.analyzer_version = format!("{}+another-build", key.analyzer_version);
        assert_eq!(other_build.schema_version, PYTHON_FILE_FACT_SCHEMA_VERSION);
        let envelope = PythonFileFactEnvelope::new(&other_build, StoredFacts::from_facts(&facts));
        let entry = store.entry_path(relative, PRODUCTION);
        if let Some(parent) = entry.parent() {
            std::fs::create_dir_all(parent).map_err(|err| err.to_string())?;
        }
        std::fs::write(&entry, framed_entry_bytes(&envelope)?).map_err(|err| err.to_string())?;
        assert!(
            matches!(store.load(&other_build), CacheLoad::Hit(_)),
            "the planted entry is well formed: its own build identity reads it"
        );
        assert!(
            matches!(store.load(&key), CacheLoad::Miss),
            "this build must not be served another build's entry"
        );
        // Positive control: the same facts stored by this build are served.
        assert_eq!(store.store(&key, &facts), Ok(true));
        assert!(matches!(store.load(&key), CacheLoad::Hit(_)));
        Ok(())
    })();
    let cleanup = std::fs::remove_dir_all(&root);
    checks?;
    cleanup.map_err(|err| err.to_string())
}

// #20594: the entry file name binds the build identity too, so two builds do
// not even share a path for the same file and content.
#[test]
fn the_entry_file_name_binds_the_build_identity() {
    let name = |identity: &str| {
        let parts = [
            PYTHON_FILE_FACT_SCHEMA_VERSION,
            identity,
            "src/a.py",
            "hash",
        ];
        format!(
            "{:016x}.json",
            seam_cache::fnv1a_64(parts.join("\0").as_bytes())
        )
    };
    let identity = crate::build_identity::cache_identity();
    assert_eq!(
        PythonFileFactKey::filename_for("src/a.py", "hash"),
        name(identity),
        "the file name is the digest of schema, build identity, path and content"
    );
}

#[test]
fn legacy_framed_entry_is_never_served() -> Result<(), String> {
    // Entries written by the pre-framing codec (flattened envelope plus a
    // trailing digest field, verified by re-serializing the decoded body)
    // must not be served by the framed reader: they read as corrupt and are
    // rebuilt, never as hits.
    let root = unique_tempdir("legacy-framing")?;
    let store = PythonFileFactStore::at(&root);
    let relative = Path::new("src/geometry.py");
    let key = PythonFileFactKey::new(relative, PRODUCTION, &root);
    let facts = extract_source_facts(relative, PRODUCTION);
    let checks = (|| -> Result<(), String> {
        let envelope = PythonFileFactEnvelope::new(&key, StoredFacts::from_facts(&facts));
        let legacy =
            seam_cache::encode_integrity_body_compact(&envelope, envelope.expected_digest()?)?;
        let entry = store.entry_path(relative, PRODUCTION);
        if let Some(parent) = entry.parent() {
            std::fs::create_dir_all(parent).map_err(|err| err.to_string())?;
        }
        std::fs::write(&entry, &legacy).map_err(|err| err.to_string())?;
        assert!(
            !matches!(store.load(&key), CacheLoad::Hit(_)),
            "a legacy-framed entry must not be served"
        );
        Ok(())
    })();
    let cleanup = std::fs::remove_dir_all(&root);
    checks?;
    cleanup.map_err(|err| err.to_string())
}

#[test]
fn framed_digest_matches_the_legacy_semantic_digest() -> Result<(), String> {
    // The framed header must be the same digest the pre-framing codec
    // computed by re-serializing the decoded envelope; otherwise the two
    // definitions could drift and silently change what verifies.
    let root = unique_tempdir("framed-digest")?;
    let relative = Path::new("src/geometry.py");
    let key = PythonFileFactKey::new(relative, PRODUCTION, &root);
    let facts = extract_source_facts(relative, PRODUCTION);
    let envelope = PythonFileFactEnvelope::new(&key, StoredFacts::from_facts(&facts));
    let framed = framed_entry_bytes(&envelope)?;
    let sep = framed
        .iter()
        .position(|byte| *byte == b'\n')
        .ok_or("framed entry carries a digest header")?;
    let header = std::str::from_utf8(&framed[..sep]).map_err(|err| err.to_string())?;
    assert_eq!(header, envelope.expected_digest()?);
    std::fs::remove_dir_all(&root).map_err(|err| err.to_string())
}

#[test]
fn a_stored_envelope_keeps_the_loose_name_answer() -> Result<(), String> {
    // The foreign index reads `loose_names` from served lexes instead of
    // lexing the file again (#10914), so the answer must survive the disk
    // round trip both ways: a name Python folds to another one is loose, a
    // name with one spelling and a non-ASCII string are not.
    let root = unique_tempdir("loose-names")?;
    let store = PythonFileFactStore::at(&root);
    let checks = (|| -> Result<(), String> {
        for (file, source, loose) in [
            ("src/folded.py", "\u{ff4b}ey = 1\n", true),
            ("src/cafe.py", "caf\u{e9} = 1\n", false),
            ("src/menu.py", "label = 'caf\u{e9}'\n", false),
        ] {
            let relative = Path::new(file);
            let facts =
                super::super::source_facts::extract_workspace_source_facts(relative, source);
            let extracted = facts.foreign_lexes.as_ref().map(|lexes| lexes.loose_names);
            assert_eq!(extracted, Some(loose), "{file}: extracted answer");
            let key = PythonFileFactKey::new(relative, source, &root);
            assert_eq!(store.store(&key, &facts), Ok(true), "{file}");
            match store.load(&key) {
                CacheLoad::Hit(served) => {
                    let served_loose = served.foreign_lexes.as_ref().map(|lexes| lexes.loose_names);
                    assert_eq!(served_loose, Some(loose), "{file}: served answer");
                    assert_eq!(served, served_view(facts), "{file}");
                }
                _ => return Err(format!("{file}: a stored envelope is served")),
            }
        }
        Ok(())
    })();
    let cleanup = std::fs::remove_dir_all(&root);
    checks?;
    cleanup.map_err(|err| err.to_string())
}

fn run_adapter(root: &Path) -> Result<LanguageDiffResult, String> {
    let options = AnalysisOptions {
        root: root.to_path_buf(),
        base: None,
        diff_file: None,
        mode: crate::analysis::AnalysisMode::Draft,
        include_unchanged_tests: false,
        resolve_tsconfig_paths: false,
        perl_facts_path: None,
        perl_producer_failure: None,
        scip_index_path: None,
        scip_manifest_path: None,
        git_timeout: None,
        git_candidate: None,
        production_like_targets: Default::default(),
        test_harnesses: Vec::new(),
        resolved_subject_identity: None,
        open_rust_index_paths: Default::default(),
    };
    let changed = [ChangedFile {
        path: PathBuf::from("src/geometry.py"),
        added_lines: vec![ChangedLine {
            line: 6,
            new_side_line: 6,
            text: "    return math.pi * radius * radius".to_string(),
        }],
        removed_lines: Vec::new(),
    }];
    PythonAdapter.analyze_diff(&options, &OraclePolicy::default(), &changed)
}

#[test]
fn a_warm_run_serves_every_file_and_an_edit_recomputes_only_that_file() -> Result<(), String> {
    let root = unique_tempdir("adapter")?;
    let checks = (|| -> Result<(), String> {
        write_file(&root.join("src/geometry.py"), PRODUCTION)?;
        write_file(&root.join("tests/test_geometry.py"), TESTS)?;
        let cold = run_adapter(&root)?;
        let warm = run_adapter(&root)?;
        assert!(
            !cold.findings.is_empty(),
            "the changed return is classified"
        );
        assert_eq!(
            format!("{:?}", cold.findings),
            format!("{:?}", warm.findings)
        );
        let (cold_stats, warm_stats) = (&cold.preview_fact_cache, &warm.preview_fact_cache);
        assert_eq!(
            (cold_stats.hits, cold_stats.misses, cold_stats.stores),
            (0, 2, 2)
        );
        assert_eq!((warm_stats.hits, warm_stats.misses), (2, 0));
        assert_eq!(warm_stats.corrupt_ignored + warm_stats.store_errors, 0);
        // An edit recomputes and re-stores only the edited file.
        write_file(
            &root.join("tests/test_geometry.py"),
            &TESTS.replace("assert math.pi > 3", "assert math.pi > 2"),
        )?;
        let edited = run_adapter(&root)?.preview_fact_cache;
        assert_eq!(
            (edited.hits, edited.misses, edited.stores),
            (1, 1, 1),
            "only the edited test file misses"
        );
        Ok(())
    })();
    let cleanup = std::fs::remove_dir_all(&root);
    checks?;
    cleanup.map_err(|err| err.to_string())
}

#[cfg(unix)]
#[test]
fn a_path_holding_a_backslash_is_neither_read_nor_persisted() -> Result<(), String> {
    let root = unique_tempdir("backslash")?;
    let store = PythonFileFactStore::at(&root);
    let checks: Result<(), String> = {
        let (facts, lookup) = stored_or_extracted_facts(
            Some(&store),
            &root,
            Path::new("src/odd\\name.py"),
            PRODUCTION,
        );
        assert!(matches!(lookup, FactLookup::Skipped));
        assert!(!facts.owners.is_empty(), "the file is still extracted");
        assert!(
            !store.dir_path().exists(),
            "nothing is written for a path the normalized key would fold"
        );
        let (_, lookup) = stored_or_extracted_facts(
            Some(&store),
            &root,
            Path::new("src/geometry.py"),
            PRODUCTION,
        );
        assert!(
            matches!(lookup, FactLookup::Miss { stored: Ok(true) }),
            "a lossless path in the same store is persisted"
        );
        Ok(())
    };
    let cleanup = std::fs::remove_dir_all(&root);
    checks?;
    cleanup.map_err(|err| err.to_string())
}

/// Plants a current-schema entry from another ripr `build`, last written
/// `age` ago, in the framed `<digest>\n<json>` shape the store writes.
fn plant_other_build_entry(
    dir: &Path,
    name: &str,
    build: &str,
    age: std::time::Duration,
) -> Result<PathBuf, String> {
    let path = dir.join(name);
    let body = format!(
        "0\n{{\"python_file_fact_schema_version\":\"{PYTHON_FILE_FACT_SCHEMA_VERSION}\",\"analyzer_version\":\"{build}\",\"file_path\":\"x.py\"}}"
    );
    std::fs::write(&path, body).map_err(|err| err.to_string())?;
    let file = std::fs::File::options()
        .write(true)
        .open(&path)
        .map_err(|err| err.to_string())?;
    file.set_modified(std::time::SystemTime::now() - age)
        .map_err(|err| err.to_string())?;
    Ok(path)
}

#[test]
fn store_prunes_old_builds_and_schemas_and_a_hit_marks_this_build_used() -> Result<(), String> {
    let root = unique_tempdir("retention")?;
    let store = PythonFileFactStore::at(&root);
    let dir = store.dir_path().to_path_buf();
    let layer = dir.parent().map(Path::to_path_buf).unwrap_or_default();
    let hour = std::time::Duration::from_hours(1);
    let checks = (|| -> Result<(), String> {
        std::fs::create_dir_all(&dir).map_err(|err| err.to_string())?;
        let newest = plant_other_build_entry(&dir, "a.json", "build-new", hour)?;
        let middle = plant_other_build_entry(&dir, "b.json", "build-mid", hour * 2)?;
        let oldest = plant_other_build_entry(&dir, "c.json", "build-old", hour * 3)?;
        let stale_schema = layer.join("1");
        std::fs::create_dir_all(&stale_schema).map_err(|err| err.to_string())?;
        std::fs::write(stale_schema.join("old.json"), b"{}").map_err(|err| err.to_string())?;
        // A newer schema belongs to a newer ripr that still reads it.
        let newer_schema = layer.join("9999");
        std::fs::create_dir_all(&newer_schema).map_err(|err| err.to_string())?;
        std::fs::write(newer_schema.join("new.json"), b"{}").map_err(|err| err.to_string())?;
        let reclaimable_before = store.reclaimable();

        let relative = Path::new("src/geometry.py");
        let key = PythonFileFactKey::new(relative, PRODUCTION, &root);
        let facts = extract_source_facts(relative, PRODUCTION);
        assert_eq!(store.store(&key, &facts), Ok(true));
        assert!(
            newest.is_file() && middle.is_file(),
            "two most recent other builds kept"
        );
        assert!(!oldest.exists(), "a third, older build is pruned");
        assert!(
            !stale_schema.exists(),
            "an older schema directory is pruned"
        );
        assert!(
            newer_schema.join("new.json").is_file(),
            "a newer schema directory is never pruned"
        );
        assert!(store.entry_path(relative, PRODUCTION).is_file());
        // The reader must recognize the entry the store really writes; if it
        // did not, every real other-build entry would be skipped, not pruned.
        assert_eq!(
            seam_cache::analyzer_version_from_entry_prefix(&store.entry_path(relative, PRODUCTION)),
            Some(crate::build_identity::cache_identity().to_string())
        );
        assert_eq!(
            reclaimable_before.entry_count, 2,
            "the third build's entry and the older schema's file were reclaimable"
        );
        assert_eq!(
            store.reclaimable().entry_count,
            0,
            "kept builds and the newer schema are not reclaimable"
        );

        assert!(matches!(store.load(&key), CacheLoad::Hit(_)));
        let marker_dir = layer.join(".build-use");
        let identity = crate::build_identity::cache_identity();
        let marked = std::fs::read_dir(&marker_dir)
            .map_err(|err| format!("a hit must create {}: {err}", marker_dir.display()))?
            .flatten()
            .any(|entry| std::fs::read_to_string(entry.path()).is_ok_and(|text| text == identity));
        assert!(marked, "a hit records this build's use marker");
        Ok(())
    })();
    let _ = std::fs::remove_dir_all(&root);
    checks
}

/// A test file with `tests` tests and as many attribute writes, class-level
/// names and helper calls: every list below is the module's, not the test's.
fn module_with_tests(tests: usize) -> String {
    let mut source = String::from(
        "import pytest\nimport rules\nfrom rules import total\n\nLIMIT = 7\nBAND = pytest.approx(1.5, rel=0.1)\n\n\ndef priced(amount):\n    cart = [amount, amount]\n    return total(cart)\n\n\n",
    );
    for n in 0..tests {
        source.push_str(&format!(
            "CAP_{n} = {n}\n\n\ndef make_{n}():\n    return rules\n\n\ndef test_{n}():\n    rules.written_{n} = {n}\n    assert priced({n}) == {n}\n\n\n"
        ));
    }
    source
}

#[test]
fn module_wide_test_facts_are_stored_once_per_file() -> Result<(), String> {
    let facts = extract_source_facts(Path::new("tests/test_rules.py"), &module_with_tests(3));
    assert_eq!(facts.tests.len(), 3);
    for test in &facts.tests {
        let rebinding = &test.constant_rebinding;
        assert!(rebinding.rewritten_names.iter().any(|n| n == "written_2"));
        assert!(rebinding.helper_names.iter().any(|n| n == "make_2"));
        assert!(!rebinding.module_constants.is_empty());
        assert!(!rebinding.module_approx_bands.is_empty());
        assert!(
            rebinding
                .outside_test_names
                .as_ref()
                .is_some_and(|names| names.iter().any(|n| n == "priced"))
        );
        assert_eq!(test.value_helpers.len(), 1, "{}", test.name);
    }
    let stored = StoredFacts::from_facts(&facts);
    assert_eq!(stored.rebinding_modules.values.len(), 1);
    assert_eq!(stored.test_value_helpers.values.len(), 1);
    let rebound = &stored.owner_module_rebound_names;
    assert!(rebound.indexes.len() > 3);
    // The module's own owner has none; its functions share the other.
    assert_eq!(
        rebound
            .values
            .iter()
            .filter(|names| !names.is_empty())
            .count(),
        1
    );
    // `LIMIT` and the three `CAP_n` are one list, not one per function.
    let constants = &stored.owner_module_constants;
    assert!(constants.values.iter().any(|list| list.len() >= 4));
    assert!(constants.values.len() <= 2, "{}", constants.values.len());
    assert_eq!(stored.test_value_helpers.tests, [[0], [0], [0]]);
    let bytes = serde_json::to_vec(&stored).map_err(|err| err.to_string())?;
    let decoded: StoredFacts = serde_json::from_slice(&bytes).map_err(|err| err.to_string())?;
    let restored = decoded.into_facts().ok_or("store did not restore")?;
    assert_eq!(restored, served_view(facts.clone()));

    let mut short = StoredFacts::from_facts(&facts);
    short.test_value_helpers.tests.pop();
    assert_eq!(short.into_facts(), None);
    let mut dangling = StoredFacts::from_facts(&facts);
    dangling.test_value_helpers.values.clear();
    assert_eq!(dangling.into_facts(), None);
    Ok(())
}

/// Twice the tests must store about twice the bytes. A module list repeated
/// per test stores about four times as many, which is what filled the per-run
/// store budget and kept large test files cold.
#[test]
fn stored_bytes_grow_with_the_file_and_not_with_its_square() -> Result<(), String> {
    let stored_bytes = |tests: usize| -> Result<usize, String> {
        let facts =
            extract_source_facts(Path::new("tests/test_rules.py"), &module_with_tests(tests));
        assert_eq!(facts.tests.len(), tests);
        serde_json::to_vec(&StoredFacts::from_facts(&facts))
            .map(|bytes| bytes.len())
            .map_err(|err| err.to_string())
    };
    let (small, large) = (stored_bytes(100)?, stored_bytes(200)?);
    assert!(
        large * 10 < small * 23,
        "100 tests store {small} bytes and 200 tests store {large}"
    );
    Ok(())
}

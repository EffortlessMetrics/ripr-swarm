#![cfg(not(ripr_lib_test_skip = "analysis::language::typescript"))]
use super::*;

#[test]
fn schema_version_pins_ast_probe_shape_facts() -> Result<(), String> {
    // #11250 added per-line probe shapes to the persisted facts, so
    // envelopes written before them must read as misses. "11" adds the
    // per-file function replacement list (#15939): a test
    // extraction persisted without it would keep crediting a stubbed
    // owner. "12" adds import-then-export forwards, class heritage,
    // namespace member calls and method-owner instance factories
    // (#15922-#15924). "13" adds the module entries' `closure` flag
    // (#13592). "14" adds the scope bindings' `namespace_member_of`
    // (#13592). "15" adds module entries through built values and
    // module-private class methods (#15928): an envelope written without
    // them would keep withholding that reach. "16" adds CommonJS export
    // writes as module entries and their `commonjs_whole` flag (#16369).
    // "18" retains the selected assertion argument offset for repair binding.
    // "19" records the default object's property names for each owner.
    // "20" records whether the test file rebinds `require`.
    // "21" records body-level NestJS testing-module receivers.
    // "22" adds module entries through exported class members and their
    // `exported_class` field (#17560).
    // "23" adds mock call sites on test-file mock registrations (#17574).
    // "24" adds rebound export slot names on owners (#19408).
    // "25" adds object property entries (#18333).
    // "27" records whether a callback passes through a factory-built export.
    // "28" adds the callback-product decorator and its symbol key source.
    // "29" collects the assertions of an awaited `waitFor` callback (#21732).
    // "30" records Effect harness identity, retains active Effect property
    // and expected-failure registrations as unresolved tests, and withholds
    // execution behind Layer providers it cannot confirm.
    assert_eq!(TYPESCRIPT_FILE_FACT_SCHEMA_VERSION, "30");
    // Use the previous generation's field layout with a valid digest, the
    // current build identity and the current entry path to isolate the version gate.
    let root = super::super::tests::ts_unique_tempdir("ts-fact-schema-stale")?;
    let store = TypeScriptFileFactStore::at(&root);
    let relative = Path::new("src/a.ts");
    let source = "export const a = 1;\n";
    let key = TypeScriptFileFactKey::with_alias_digest(relative, source, &root, (0, 0));
    let facts = FileFacts {
        parse_error: None,
        owners: Vec::new(),
        export_facts: super::super::related_tests::ModuleExportFacts::default(),
        phase_two: super::super::owners::PhaseTwoFacts::default(),
    };
    let mut stale = TypeScriptFileFactEnvelope::new(&key, facts.clone(), None, None);
    stale.typescript_file_fact_schema_version = "20".to_string();
    let digest = stale.expected_digest()?;
    let bytes = seam_cache::encode_integrity_body(&stale, digest)?;
    let wire: serde_json::Value = serde_json::from_slice(&bytes).map_err(|err| err.to_string())?;
    let exports = wire
        .pointer("/file_facts/export_facts")
        .ok_or("missing export facts")?;
    assert!(exports.get("commonjs_names_complete").is_none());
    assert!(exports.get("plain_require_local").is_none());
    std::fs::create_dir_all(store.dir_path()).map_err(|err| {
        format!(
            "create stale-schema entry dir {}: {err}",
            store.dir_path().display()
        )
    })?;
    let entry = store.entry_path(relative, source);
    std::fs::write(&entry, &bytes)
        .map_err(|err| format!("write stale-schema entry {}: {err}", entry.display()))?;
    let stale_load = store.load(&key);
    // Positive control: a current-schema envelope at the same path is
    // a hit, so the miss above is the version gate, not a misplaced
    // file.
    let current = TypeScriptFileFactEnvelope::new(&key, facts, None, None);
    let digest = current.expected_digest()?;
    let bytes = seam_cache::encode_integrity_body(&current, digest)?;
    std::fs::write(&entry, &bytes)
        .map_err(|err| format!("write current-schema entry {}: {err}", entry.display()))?;
    let current_load = store.load(&key);
    let _ = std::fs::remove_dir_all(&root);
    assert!(
        matches!(stale_load, CacheLoad::Miss),
        "a stale-schema envelope must read as a miss"
    );
    assert!(
        matches!(current_load, CacheLoad::Hit(_)),
        "a current-schema envelope at the same path must be a hit"
    );
    Ok(())
}

// #20594: a fact field can change without a schema bump only because an
// entry another build wrote is never served. The envelope repeats the build
// identity, so an entry with this schema version, this path, this content and
// a valid digest still misses when another build wrote it. The positive
// control writes the same envelope under this build and is served.
#[test]
fn an_entry_from_another_build_is_never_served() -> Result<(), String> {
    let root = super::super::tests::ts_unique_tempdir("ts-fact-other-build")?;
    let store = TypeScriptFileFactStore::at(&root);
    let relative = Path::new("src/a.ts");
    let source = "export const a = 1;\n";
    let key = TypeScriptFileFactKey::with_alias_digest(relative, source, &root, (0, 0));
    let facts = FileFacts {
        parse_error: None,
        owners: Vec::new(),
        export_facts: super::super::related_tests::ModuleExportFacts::default(),
        phase_two: super::super::owners::PhaseTwoFacts::default(),
    };
    let mut other_build = key.clone();
    other_build.analyzer_version = format!("{}+another-build", key.analyzer_version);
    assert_eq!(
        other_build.schema_version,
        TYPESCRIPT_FILE_FACT_SCHEMA_VERSION
    );
    let planted = TypeScriptFileFactEnvelope::new(&other_build, facts.clone(), None, None);
    let digest = planted.expected_digest()?;
    let bytes = seam_cache::encode_integrity_body(&planted, digest)?;
    std::fs::create_dir_all(store.dir_path()).map_err(|err| err.to_string())?;
    let entry = store.entry_path(relative, source);
    std::fs::write(&entry, &bytes).map_err(|err| err.to_string())?;
    let own_identity_load = store.load(&other_build);
    let other_build_load = store.load(&key);
    let current = TypeScriptFileFactEnvelope::new(&key, facts, None, None);
    let digest = current.expected_digest()?;
    let bytes = seam_cache::encode_integrity_body(&current, digest)?;
    std::fs::write(&entry, &bytes).map_err(|err| err.to_string())?;
    let current_load = store.load(&key);
    let _ = std::fs::remove_dir_all(&root);
    assert!(
        matches!(own_identity_load, CacheLoad::Hit(_)),
        "the planted entry is well formed: its own build identity reads it"
    );
    assert!(
        matches!(other_build_load, CacheLoad::Miss),
        "this build must not be served another build's entry"
    );
    assert!(
        matches!(current_load, CacheLoad::Hit(_)),
        "the same envelope written by this build is served"
    );
    Ok(())
}

// #20594: the entry file name binds the build identity too.
#[test]
fn the_entry_file_name_binds_the_build_identity() {
    let parts = [
        TYPESCRIPT_FILE_FACT_SCHEMA_VERSION,
        crate::build_identity::cache_identity(),
        "src/a.ts",
        "hash",
    ];
    assert_eq!(
        TypeScriptFileFactKey::filename_for("src/a.ts", "hash"),
        format!(
            "{:016x}.json",
            seam_cache::fnv1a_64(parts.join("\0").as_bytes())
        ),
        "the file name is the digest of schema, build identity, path and content"
    );
}

#[test]
fn store_prunes_old_builds_and_schemas_and_a_hit_marks_this_build_used() -> Result<(), String> {
    let root = super::super::tests::ts_unique_tempdir("ts-fact-retention")?;
    let store = TypeScriptFileFactStore::at(&root);
    let dir = store.dir_path().to_path_buf();
    let layer = dir.parent().map(Path::to_path_buf).unwrap_or_default();
    let hour = std::time::Duration::from_hours(1);
    let plant = |name: &str, build: &str, age: std::time::Duration| -> Result<PathBuf, String> {
        let path = dir.join(name);
        let body = format!(
            "{{\"typescript_file_fact_schema_version\":\"{TYPESCRIPT_FILE_FACT_SCHEMA_VERSION}\",\"analyzer_version\":\"{build}\",\"file_path\":\"x.ts\"}}"
        );
        std::fs::write(&path, body).map_err(|err| err.to_string())?;
        std::fs::File::options()
            .write(true)
            .open(&path)
            .and_then(|file| file.set_modified(std::time::SystemTime::now() - age))
            .map_err(|err| err.to_string())?;
        Ok(path)
    };
    let checks = (|| -> Result<(), String> {
        std::fs::create_dir_all(&dir).map_err(|err| err.to_string())?;
        let newest = plant("a.json", "build-new", hour)?;
        let middle = plant("b.json", "build-mid", hour * 2)?;
        let oldest = plant("c.json", "build-old", hour * 3)?;
        let stale_schema = layer.join("1");
        std::fs::create_dir_all(&stale_schema).map_err(|err| err.to_string())?;
        std::fs::write(stale_schema.join("old.json"), b"{}").map_err(|err| err.to_string())?;
        // A newer schema belongs to a newer ripr that still reads it.
        let newer_schema = layer.join("9999");
        std::fs::create_dir_all(&newer_schema).map_err(|err| err.to_string())?;
        std::fs::write(newer_schema.join("new.json"), b"{}").map_err(|err| err.to_string())?;
        // Reclaimable is what the next prune removes: the third build's entry
        // and the older schema's file, not the newer schema.
        assert_eq!(store.reclaimable().entry_count, 2);

        let relative = Path::new("src/a.ts");
        let source = "export const a = 1;\n";
        let key = TypeScriptFileFactKey::with_alias_digest(relative, source, &root, (0, 0));
        let facts = FileFacts {
            parse_error: None,
            owners: Vec::new(),
            export_facts: super::super::related_tests::ModuleExportFacts::default(),
            phase_two: super::super::owners::PhaseTwoFacts::default(),
        };
        assert_eq!(store.store(&key, &facts, None, None), Ok(true));
        // The reader must recognize the entry the store really writes; if
        // it did not, every real other-build entry would be skipped.
        assert_eq!(
            seam_cache::analyzer_version_from_entry_prefix(&store.entry_path(relative, source)),
            Some(crate::build_identity::cache_identity().to_string())
        );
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
        assert_eq!(store.reclaimable().entry_count, 0);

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

#[test]
fn envelope_round_trips_through_codec() -> Result<(), String> {
    let key = TypeScriptFileFactKey::with_alias_digest(
        Path::new("src/a.ts"),
        "export const a = 1;\n",
        Path::new("/workspace"),
        (7, 9),
    );
    let facts = FileFacts {
        parse_error: None,
        owners: Vec::new(),
        export_facts: super::super::related_tests::ModuleExportFacts::default(),
        phase_two: super::super::owners::PhaseTwoFacts::default(),
    };
    let envelope = TypeScriptFileFactEnvelope::new(&key, facts.clone(), None, None);
    let digest = envelope.expected_digest()?;
    let bytes = seam_cache::encode_integrity_body(&envelope, digest)?;
    let decoded: TypeScriptFileFactEnvelope = serde_json::from_slice(&bytes)
        .map_err(|err| format!("decode round-tripped envelope: {err}"))?;
    assert!(decoded.matches_key(&key));
    decoded.validate_integrity()?;
    assert_eq!(decoded.file_facts.parse_error, facts.parse_error);
    Ok(())
}

#[test]
fn tampered_envelope_fails_integrity() -> Result<(), String> {
    let key = TypeScriptFileFactKey::with_alias_digest(
        Path::new("src/a.ts"),
        "export const a = 1;\n",
        Path::new("/workspace"),
        (0, 0),
    );
    let facts = FileFacts {
        parse_error: None,
        owners: Vec::new(),
        export_facts: super::super::related_tests::ModuleExportFacts::default(),
        phase_two: super::super::owners::PhaseTwoFacts::default(),
    };
    let envelope = TypeScriptFileFactEnvelope::new(&key, facts, None, None);
    let digest = envelope.expected_digest()?;
    let bytes = seam_cache::encode_integrity_body(&envelope, digest)?;
    // Every single-byte flip, not one position: where a fixed offset
    // lands depends on the build identity's length. A tampered entry is
    // either refused (decode, key or digest) or carries exactly the
    // original content: a flip inside the name of a defaulted empty
    // field decodes to the same facts, and the semantic digest binds
    // content, not spelling.
    let mut refused_by_key_or_digest = 0usize;
    for flip in 0..bytes.len() {
        let mut tampered = bytes.clone();
        tampered[flip] = tampered[flip].wrapping_add(1);
        let Ok(decoded) = serde_json::from_slice::<TypeScriptFileFactEnvelope>(&tampered) else {
            continue;
        };
        if !decoded.matches_key(&key) || decoded.validate_integrity().is_err() {
            refused_by_key_or_digest += 1;
            continue;
        }
        let digest = decoded.expected_digest()?;
        assert_eq!(
            seam_cache::encode_integrity_body(&decoded, digest)?,
            bytes,
            "flip at byte {flip} was served with different content"
        );
    }
    assert!(
        refused_by_key_or_digest > 0,
        "no flip reached the key or digest check"
    );
    Ok(())
}

#[test]
fn current_schema_round_trips_the_selected_argument_offset() -> Result<(), String> {
    // A warm run must read the same repair-binding offset a cold run
    // extracted; a serializer that dropped it would withhold a packet only
    // when the cache is warm.
    let root = super::super::tests::ts_unique_tempdir("ts-fact-observed-start")?;
    let store = TypeScriptFileFactStore::at(&root);
    let relative = Path::new("test/a.test.ts");
    let source = "import { it, expect } from 'vitest';\nimport { discount as d } from '../src/price';\nit('checks', () => { expect(d(200)).toBe(180); });\n";
    let extraction = super::super::tests_extract::extract_tests_with_expansion(relative, source);
    let start = extraction
        .0
        .first()
        .and_then(|test| test.assertions.first())
        .and_then(|assertion| assertion.observed_start)
        .ok_or("extraction recorded no selected argument offset")?;
    assert_eq!(
        source.get(start as usize..start as usize + 6),
        Some("d(200)")
    );
    let key = TypeScriptFileFactKey::with_alias_digest(relative, source, &root, (0, 0));
    let facts = FileFacts {
        parse_error: None,
        owners: Vec::new(),
        export_facts: super::super::related_tests::ModuleExportFacts::default(),
        phase_two: super::super::owners::PhaseTwoFacts::default(),
    };
    // The production writer, so a writer that dropped the extraction fails here.
    let stored = store.store(&key, &facts, Some(&extraction), None);
    let loaded = store.load(&key);
    let _ = std::fs::remove_dir_all(&root);
    assert_eq!(
        stored,
        Ok(true),
        "the production writer must persist the entry"
    );
    let CacheLoad::Hit(persisted) = loaded else {
        return Err("a current-schema envelope must be a hit".to_string());
    };
    let reloaded = persisted
        .test_extraction
        .as_ref()
        .and_then(|extraction| extraction.0.first())
        .and_then(|test| test.assertions.first())
        .and_then(|assertion| assertion.observed_start);
    assert_eq!(reloaded, Some(start));
    Ok(())
}

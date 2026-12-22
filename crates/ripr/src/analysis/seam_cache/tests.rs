use super::*;
use crate::analysis::seam_classification::ClassifiedSeam;
use crate::analysis::seams::{
    ExpectedSink, RepoSeam, RequiredDiscriminator, SeamGripClass, SeamKind,
};
use crate::analysis::test_grip_evidence::TestGripEvidence;
use crate::domain::{Confidence, StageEvidence, StageState};
use std::collections::BTreeMap;
use std::path::PathBuf;

#[test]
fn property_cache_identity_separates_operational_failure_recovery() {
    use crate::analysis::workspace::MetadataProbeFailure;
    let missing = provider_cache_identity(Err(MetadataProbeFailure::UnsuccessfulExit(Some(101))));
    let capture = provider_cache_identity(Err(MetadataProbeFailure::CaptureCreate(
        std::io::ErrorKind::NotFound,
    )));
    assert_ne!(missing, capture);
    assert_ne!(missing, provider_cache_identity(Ok(None)));
    assert_ne!(
        missing,
        provider_cache_identity(Ok(Some("verified-generation".into())))
    );
    assert_eq!(
        missing,
        provider_cache_identity(Err(MetadataProbeFailure::UnsuccessfulExit(Some(101))))
    );
}

#[test]
fn folding_file_fact_key_digests_matches_folding_bytes() {
    // Includes a Windows separator and non-UTF-8 bytes, the two inputs
    // `push` normalizes or hashes rather than copying.
    let files: [(PathBuf, &[u8]); 3] = [
        (PathBuf::from("src/a.rs"), b"pub fn a() {}\n"),
        (PathBuf::from("src\\b.rs"), b"// \xff\xfe\n"),
        (PathBuf::from("tests/c.rs"), b""),
    ];
    let mut from_bytes = FilesContentHashBuilder::new();
    let mut from_keys = FilesContentHashBuilder::new();
    for (path, bytes) in &files {
        from_bytes.push(path, bytes);
        from_keys.push_digest(path, RepoFileFactCacheKey::new(path, bytes).content_hash());
    }
    let expected = from_bytes.finish();
    assert_eq!(from_keys.finish(), expected);
    let loaded: Vec<(PathBuf, Vec<u8>)> = files
        .iter()
        .map(|(path, bytes)| (path.clone(), bytes.to_vec()))
        .collect();
    assert_eq!(files_content_hash(&loaded), expected);

    // A different byte in one file must change the folded digest.
    let mut edited = FilesContentHashBuilder::new();
    for (path, bytes) in &files {
        let bytes: &[u8] = if path.ends_with("a.rs") {
            b"pub fn a() { }\n"
        } else {
            bytes
        };
        edited.push_digest(path, RepoFileFactCacheKey::new(path, bytes).content_hash());
    }
    assert_ne!(edited.finish(), expected);
}

#[test]
fn file_fact_key_unifies_path_spellings_of_one_file() -> Result<(), String> {
    use crate::analysis::syntax::{RaRustSyntaxAdapter, RustSyntaxAdapter};
    // #13887: one file must keep one cache identity across the path
    // spellings different callers produce (native separator, forward
    // slash, `./` prefix; on Windows also case and verbatim prefix).
    let scratch = integrity_scratch("key-path-spelling")?;
    let cache = RepoFileFactCache::at_dir(scratch.0.clone());
    let source = "#[path = \"other.rs\"]\nmod other;\npub fn f(x: u32) -> u32 { x + 1 }\n#[test]\nfn changes_f() { assert_eq!(f(1), 2); }\n";
    let facts = RaRustSyntaxAdapter.summarize_file(Path::new("./src/lib.rs"), source)?;
    let assert_requested_identity = |loaded: &FileFacts, path: &Path| {
        assert_eq!(loaded.path, path);
        assert_eq!(loaded.tests.len(), 1);
        for function in &loaded.functions {
            assert_eq!(function.file, path);
            assert_eq!(
                function.id.0,
                format!(
                    "{}::{}",
                    crate::analysis::stable_path_text(path),
                    function.name
                )
            );
        }
        for test in &loaded.tests {
            assert_eq!(test.file, path);
        }
        assert_eq!(loaded.module_declarations, facts.module_declarations);
    };
    let stored = RepoFileFactCacheKey::new(Path::new("./src/lib.rs"), source.as_bytes());
    cache.store_file_facts(&stored, &facts)?;
    for spelling in ["src/lib.rs", "./src/lib.rs"] {
        let key = RepoFileFactCacheKey::new(Path::new(spelling), source.as_bytes());
        match cache.load_file_facts_for_path(&key, Path::new(spelling)) {
            // A hit serves all file-local identities under the caller's
            // requested spelling, not the stored producer's spelling.
            CacheLoad::Hit(loaded) => {
                assert_requested_identity(&loaded, Path::new(spelling));
            }
            other => {
                return Err(format!("spelling {spelling} must hit: {other:?}"));
            }
        }
        assert!(
            cache.known_file_paths().contains(Path::new(spelling)),
            "known paths must recognize spelling {spelling}"
        );
    }
    // On Windows the native separator spelling is the same file; on Unix
    // a backslash is an ordinary filename character and stays distinct.
    #[cfg(windows)]
    {
        let key = RepoFileFactCacheKey::new(Path::new(r"src\lib.rs"), source.as_bytes());
        assert!(
            matches!(cache.load_file_facts(&key), CacheLoad::Hit(_)),
            "windows separator spelling must hit the stored entry"
        );
        // Facts summarized under the backslash spelling are served under
        // the canonical identity path.
        let backslash_facts =
            RaRustSyntaxAdapter.summarize_file(Path::new(r"src\other.rs"), source)?;
        let backslash_key =
            RepoFileFactCacheKey::new(Path::new(r"src\other.rs"), source.as_bytes());
        cache.store_file_facts(&backslash_key, &backslash_facts)?;
        let canonical = RepoFileFactCacheKey::new(Path::new("src/other.rs"), source.as_bytes());
        match cache.load_file_facts_for_path(&canonical, Path::new("src/other.rs")) {
            CacheLoad::Hit(loaded) => {
                assert_requested_identity(&loaded, Path::new("src/other.rs"));
            }
            other => return Err(format!("canonical spelling must hit: {other:?}")),
        }
    }
    #[cfg(not(windows))]
    {
        let key = RepoFileFactCacheKey::new(Path::new(r"src\lib.rs"), source.as_bytes());
        assert!(
            matches!(cache.load_file_facts(&key), CacheLoad::Miss),
            "unix backslash spelling is a distinct file and must miss"
        );
    }
    // Windows filesystems are case-insensitive and canonicalized forms
    // carry a verbatim prefix; both spellings name the same file.
    #[cfg(windows)]
    for spelling in [r"Src\Lib.rs", "SRC/LIB.RS"] {
        let key = RepoFileFactCacheKey::new(Path::new(spelling), source.as_bytes());
        assert!(
            matches!(cache.load_file_facts(&key), CacheLoad::Hit(_)),
            "windows spelling {spelling} must hit the stored entry"
        );
    }
    #[cfg(windows)]
    {
        // Built from components so the test carries no absolute machine
        // path literal (check-local-context).
        let abs_path = PathBuf::from(format!("{}:/", 'C'))
            .join("repo")
            .join("src")
            .join("lib.rs");
        let abs = RepoFileFactCacheKey::new(&abs_path, source.as_bytes());
        cache.store_file_facts(&abs, &facts)?;
        let verbatim_path = PathBuf::from(format!(r"\\?\{}", abs_path.display()));
        let verbatim = RepoFileFactCacheKey::new(&verbatim_path, source.as_bytes());
        assert!(
            matches!(cache.load_file_facts(&verbatim), CacheLoad::Hit(_)),
            "verbatim spelling must hit the plain absolute entry"
        );
    }
    // Distinct files and distinct content keep distinct identities.
    #[cfg(not(windows))]
    {
        let case_variant = RepoFileFactCacheKey::new(Path::new("Src/Lib.rs"), source.as_bytes());
        assert!(
            matches!(cache.load_file_facts(&case_variant), CacheLoad::Miss),
            "case-sensitive filesystems keep case-distinct files apart"
        );
    }
    let other_path = RepoFileFactCacheKey::new(Path::new("src/another.rs"), source.as_bytes());
    assert!(matches!(
        cache.load_file_facts(&other_path),
        CacheLoad::Miss
    ));
    assert!(matches!(
        cache.load_file_facts_for_path(&stored, Path::new("src/another.rs")),
        CacheLoad::Miss
    ));
    let other_content = RepoFileFactCacheKey::new(Path::new("src/lib.rs"), b"pub fn f() {}\n");
    assert!(matches!(
        cache.load_file_facts(&other_content),
        CacheLoad::Miss
    ));
    Ok(())
}

#[test]
fn producer_directories_match_the_maintenance_inventory() -> Result<(), String> {
    let root = Path::new("/workspace");
    let base = cache_base_dir(root);
    let full = RepoSeamFactCache::at(root);
    let compact = RepoSeamFactCache::at_compact_classified(root);
    let corpus = RepoCorpusFingerprintCache::at(root);
    let files = RepoFileFactCache::at(root);
    #[cfg(feature = "lang-typescript")]
    let ts_facts = TypeScriptFileFactStore::at(root);
    #[cfg(feature = "lang-python")]
    let py_facts = PythonFileFactStore::at(root);
    let scans = RepoModuleTreeScanCache::at(root);
    let counts = RepoSeamCountCache::at(root);
    let scoped = RepoScopedInventoryCache::at(root);
    let macro_sites = RepoMacroSiteScanCache::at(root).entry_dir().0;
    let mut produced: Vec<&std::path::Path> = vec![
        &full.dir,
        &full.sharded_dir,
        &compact.dir,
        &compact.sharded_dir,
        &corpus.dir,
        &files.dir,
    ];
    #[cfg(feature = "lang-typescript")]
    produced.push(ts_facts.dir_path());
    #[cfg(feature = "lang-python")]
    produced.push(py_facts.dir_path());
    produced.extend([&scans.dir, &macro_sites, &counts.dir, &scoped.dir].map(PathBuf::as_path));
    let actual: BTreeSet<_> = produced
        .into_iter()
        .map(|path| {
            path.strip_prefix(&base)
                .map_err(|error| format!("producer stays under cache root: {error}"))?
                .components()
                .next()
                .ok_or_else(|| "producer has no layer".to_string())?
                .as_os_str()
                .to_str()
                .ok_or_else(|| "layer is not UTF-8".to_string())
        })
        .collect::<Result<_, _>>()?;
    // The TypeScript and Python layers stay registered without their
    // features (the `cache clear` leftover convention, same as
    // `SeamCounts`), but no producer runs to produce them, so a build
    // without the feature cannot claim they were produced.
    let expected: BTreeSet<_> = cache_layer_names()
        .iter()
        .copied()
        .filter(|name| cfg!(feature = "lang-typescript") || *name != "typescript-file-facts")
        .filter(|name| cfg!(feature = "lang-python") || *name != "python-file-facts")
        .collect();
    assert_eq!(
        actual, expected,
        "every produced layer must be maintainable"
    );
    let registered: BTreeSet<_> = cache_layer_names().iter().copied().collect();
    assert_eq!(
        registered.len(),
        cache_layer_names().len(),
        "duplicate layer name"
    );
    Ok(())
}

/// xtask's cache report recognizes shard sets by the `-sharded` suffix
/// on the layer name, so the registry must keep that suffix bound to
/// exactly the sharded half of each classified family.
#[test]
fn sharded_layers_carry_the_suffix_cache_maintenance_reads() {
    let families = [
        ClassifiedCacheFamily::SeamFacts,
        ClassifiedCacheFamily::CompactClassifiedSeams,
    ];
    let mut sharded = BTreeSet::new();
    for family in families {
        let (layer, sharded_layer) = family.layers();
        assert_eq!(
            sharded_layer.name(),
            format!("{}-sharded", layer.name()),
            "sharded layer must be its family name plus `-sharded`"
        );
        sharded.insert(sharded_layer.name());
    }
    let suffixed: BTreeSet<_> = cache_layer_names()
        .iter()
        .copied()
        .filter(|name| name.ends_with("-sharded"))
        .collect();
    assert_eq!(
        suffixed, sharded,
        "only sharded layers may carry the `-sharded` suffix"
    );
}

#[test]
fn producer_cannot_bypass_the_registered_layer_path() {
    // Path from the manifest and a marker without the brace, so the read
    // and the split hold wherever this module's body lives (#15193).
    let source = include_str!(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/src/analysis/seam_cache.rs"
    ));
    let production = source
        .split_once("#[cfg(test)]\nmod tests")
        .map(|(production, _)| production)
        .unwrap_or(source);
    // One definition and one call in cache_layer_dir. A new producer that
    // calls cache_base_dir directly would skip the shared inventory.
    assert_eq!(
        production.matches("cache_base_dir(").count(),
        2,
        "cache producers must construct direct children through cache_layer_dir"
    );
}

/// Cache-bump pin: composed source roles change every cached
/// derivation that embeds them (#3533), and trial evidence parity
/// changes classified-seam content for registered-harness workspaces
/// (#3603). Each version here was bumped on purpose; a future change
/// must move these pins in the same PR as its semantic change so no
/// warm cache serves stale roles.
#[test]
fn schema_versions_pin_the_role_composition_generation() {
    // 0.9 -> 1.0: comment/string masking changed the extracted
    // FileFacts.calls/literals content (#3633 review). Still no bump
    // for the harness registry itself: it re-applies after the
    // file-fact cache loads, so #3636 cannot be bypassed by a warm
    // file-fact hit.
    // 1.0 -> 1.1: the guarded-Result-match oracle (#3709) changed the
    // extracted FileFacts assertions vocabulary (new
    // `guarded_result_match` kind and statement suppression), so a
    // warm pre-extension file-fact hit cannot reuse the old oracle
    // semantics.
    // 1.1 -> 1.2: the guarded-Result-match grammar gained the
    // guarded-routing form (guarded accept arm + loud catch-all, no
    // `Ok` arm), changing both which statements are suppressed from
    // the generic joiners and which oracle facts are emitted. A warm
    // 1.1 hit demonstrably replays the pre-routing classification
    // (observed on a real fixture during #3709), so the generation
    // moves again.
    // 1.2 -> 1.3: the #3731 review fixes changed the guarded grammar
    // again (bounded depth-0 terminal-arm grammar, first-comma
    // `matches!` pattern slice, bare-scrutinee shadow gate), so a
    // warm pre-fix 1.2 hit would serve conditional-failure matches
    // and message-sliced pins as live oracle facts.
    // 1.3 -> 1.4: the #3731 review round-4 fixes change which guarded
    // oracles exist again (successful exits stop terminating arms; a
    // downcast pin requires the cast's own observed result, with
    // expect/unwrap as observers), so a warm pre-fix 1.3 hit would
    // serve successful-exit and unobserved-downcast oracles as live
    // facts.
    // 1.4 -> 1.5: the #3731 review round-5 fixes change which guarded
    // oracles exist again (binding-rooted guard-equality pins,
    // first-control-transfer termination, every-arm pin collection),
    // so a warm pre-fix 1.4 hit would serve unrelated-guard pins,
    // successful-transfer arms, and single-pin texts as live facts.
    // 1.5 -> 1.6: the #3731 review round-6 fixes change which guarded
    // oracles exist again (divergence-participating body pins,
    // escape-free if-form termination, per-pin truncation with an
    // untruncated join), so a warm pre-fix 1.5 hit would serve
    // dead-computation pins, escape-path arms, and overall-truncated
    // pin lists as live facts.
    // 1.6 -> 1.7: the guarded facts gain the Ok-arm observation
    // decision (RIPR-SPEC-0175), so a warm pre-bump hit would serve
    // routing-form and payload-ignoring facts without the decision as
    // live facts.
    // 1.7 -> 1.8: the parser-backed shadow facts (#3727 Slice A,
    // RIPR-SPEC-0175) — `nested_fn_names`/`let_bindings` on
    // `FunctionFact`/`TestFact` plus the flag-law shadow-authority
    // switch in both consumers. A warm pre-bump hit would serve
    // parser-backed files without the fact fields, and the flag law
    // reads empty facts on those files as real "no shadow" — silently
    // retiring the lexical scanners' defeats.
    // 1.8 -> 1.9: the Rust nesting budget moves over-deep sources to
    // lexical fallback, so a warm pre-bump parser-backed hit must miss.
    // 1.11 -> 1.12: impl_attrs carries the cross-language FFI marker.
    // 1.12 -> 1.13: impl_context records the function's impl self type (#4558).
    // 1.13 -> 1.14: `FunctionFact` gains the parser's item container
    // (#4478); a warm pre-bump hit would read every owner as `Unknown`.
    // 1.20 -> 1.21: bodies and shape text are spans into `source`
    // (#5415 step 2); bare-string predecessor bodies must not replay.
    // 1.23: combine span wire with the independent #5713 1.21/1.22
    // discarded matcher refusal and consumed terminal guard facts.
    // 1.24: balanced terminal guards and actual first-failure refusal.
    // 1.21 -> 1.22: file-level `calls` are derived, not stored
    // (#5415 step 3); legacy payloads carry a dead copy.
    // 1.28: combine #5713/#6701 facts with #6820 derived file calls.
    // 1.28 -> 1.29: probe shapes gain the parser-owned end byte (#5336).
    // 1.29 -> 1.30: Rust 2021 parse fallback and char/byte literal
    // facts (#5359).
    // 1.30 -> 1.31: the #6673 asserted-Err guarded-match form.
    // 1.31 -> 1.32: compact module item scopes for helper crediting (#5363).
    // 1.32 -> 1.33: stored trusted-macro binding candidates (#5363).
    // 1.33 -> 1.34: consumed-call shape flag (#6677).
    // 1.34 -> 1.36: inline expect-test oracles and trusted `expect`
    // (#6578); 1.35 is allocated to #7828.
    // 1.36 -> 1.37: combine expect-test facts and JSON binding candidates.
    // 1.38 -> 1.39: accepted-Err guarded-match form (RIPR-SPEC-0175).
    // 1.39 -> 1.40: field-assignment probe shapes (RIPR-SPEC-0228).
    // 1.40 -> 1.41: trusted `expect_file` binding candidates (#6578).
    // 1.41 -> 1.42: macro-body binding candidates (#5991).
    // 1.43 -> 1.44: `extern crate x as std` binding candidates (#8388).
    // 1.44 -> 1.45: never-executed oracle statements dropped (#7638).
    // 1.45 -> 1.46: typed function-pointer alias facts (#9478).
    // 1.46 -> 1.47: `cfg_attr(<known-true>, test)` marks a test (#9442).
    // 1.47 -> 1.48: arrow-row oracles (RIPR-SPEC-0231 rule 9, #9619).
    // 1.48 -> 1.49: call-in-term accumulator probe (RIPR-SPEC-0360, #9478).
    // 1.49 -> 1.50: arrow row inputs substituted (RIPR-SPEC-0231 rule 9, #10797).
    // 1.55 -> 1.56: path-value `.map(owner)` synthetic call facts (#9478).
    // 1.56 -> 1.57: Verus guard facts on file facts (#10747).
    // 1.57 -> 1.58: positive Err-enclosing allowlist (#12474).
    // 1.58 -> 1.59: file-fact keys carry the normalized path spelling (#13887).
    // 1.59 -> 1.60: tail if/else branch values probed as return_value (#14385).
    // 1.60 -> 1.61: digest-framed entries verified over stored bytes (#9216).
    // 1.62 -> 1.63: unit tail statement blocks are not return values (#15459).
    // 1.63 -> 1.64: `env`/`option_env` binding candidates (#14116).
    // 1.64 -> 1.65: `include_bytes`/`include_str` binding candidates (#14116).
    // 1.65 -> 1.66: item-position `include!` binds any name (#16060).
    // 1.66 -> 1.67: grouped `self` import binding `serde_json` (#10357).
    // 1.67 -> 1.68: `anyhow` binding candidates (#10357).
    // 1.68 -> 1.69: item macros naming `serde_json` (#16388).
    // 1.69 -> 1.70: property macro binding-only identifiers (#10864).
    // 1.70 -> 1.71: expect-test fallback assertions require their receiver (#7878).
    // 1.71 -> 1.72: `Err(..)` payload error-path shape for any type name (#18664).
    // 1.72 -> 1.73: method `.expect` in macro args not an `expect!` binding (#7901).
    // 1.73 -> 1.74: block-level `#[path] mod` declarations (#19984).
    assert_eq!(FILE_FACT_CACHE_SCHEMA_VERSION, "1.74");
    // 1.4 -> 1.5: metadata-sourced harness validation (#3634) flips
    // verdicts for workspaces the manifest emulation approximated.
    // 1.5 -> 1.6: the #3636 reachability authority excludes
    // unreachable harness trial constructions from the
    // executable-test denominator.
    // 1.6 -> 1.7 / 1.7 -> 1.8 / 1.8 -> 1.9 / 1.9 -> 1.10: the #3731
    // review fixes (and their round-4, round-5, and round-6
    // continuations) change which guarded oracles exist and what they
    // confirm (terminal grammar, first-comma slice, bare-scrutinee and
    // exact-variant confirmation gates, successful exits, observed-cast
    // pins, foreign-import and callee-identity gates, binding-rooted
    // guard pins, first-transfer termination, all-arm pin collection,
    // bare-only repo scrutinees, nested-import defeats, lib-target
    // own-crate names, divergence-participating body pins, escape-free
    // if-forms, cross-package same-name defeats), so classified seams
    // derived from pre-fix oracle facts must miss.
    // 1.10 -> 1.11: the guarded facts gain the Ok-arm observation
    // decision (RIPR-SPEC-0175) and the confirmation gates require it
    // for success-payload return-value probes and seams.
    // 1.11 -> 1.12: the parser-backed shadow facts (#3727 Slice A,
    // RIPR-SPEC-0175) switch the shadow authority behind the
    // `SeamCalleeCall` relation and the guarded-match oracle on the
    // file's `used_lexical_fallback` flag. The classified cache loads
    // BEFORE any file-fact rebuild, so the 1.8 file-fact bump cannot
    // reach it — a warm pre-bump classified hit would serve pre-#3727
    // shadow classification for warm workspaces indefinitely.
    // 1.12 -> 1.13: match-arm pattern literals exclude quoted comment
    // text (#3766), so a sibling assertion observed only through a
    // pattern comment stops confirming the changed arm.
    // 1.13 -> 1.14: a predicate boundary naming a same-file integer
    // `const` resolves through the shared named-constant lookup, so a
    // warm pre-bump hit would keep an unclosable boundary gap open.
    // 1.14 -> 1.15: the Rust nesting budget moves over-deep sources to
    // lexical fallback, so classified seams derived from their old
    // parser-backed facts must miss.
    // 1.15 -> 1.16: typed semantic-body integrity (#4382).
    // 1.16 -> 1.17: BOM / non-UTF-8 Rust source decoding (#4597).
    // 1.17 -> 1.18: full classified evidence may carry a producer-owned
    // Integration new-test proposal (#4576); a warm main 1.17 hit would
    // hide Proposed targets.
    // 1.18 -> 1.19: function impl context (#4558) relates sibling-crate
    // `Type::method()` calls.
    // 1.19 -> 1.20: owner-return pins (#4478) confirm return-value
    // probes the token rule left unconfirmed.
    // 1.22 -> 1.23: integrate shared return-oracle admission after #4748.
    // 1.29 -> 1.30: related-test table body (memory/size, no evidence change).
    // 1.30 -> 1.31: unresolved seam reach reads opaque (#5411).
    // 1.31 -> 1.32: weak grip requires established activation (#5946).
    // 1.32 -> 1.33: bool-owner `assert!` pins (RIPR-SPEC-0197).
    // 1.34: combine those pins with #5713 consumed terminal guards.
    // 1.35: balanced terminal guards and actual first-failure refusal.
    // 1.33 -> 1.34: a statically contradicted exact-value assertion
    // keeps at most weak oracle credit and keeps the gap open (#6026).
    // 1.38: compose #5713 with landed #6701; refuse both predecessors.
    // 1.39 -> 1.40: probe shapes gain the parser-owned end byte (#5336).
    // 1.41: #6673 asserted-Err pins, #6695 ok_or propagation and the
    // sibling-variant reveal gate.
    // 1.41 -> 1.42: unresolved boundary inputs read infection unknown
    // (#6674, #6693, #6672, #6671).
    // 1.42 -> 1.43: one error_variant seam per error constructor (#6914).
    // 1.43 -> 1.44: returned chains and wrapping calls are twins (#6935,
    // #6938).
    // 1.44 -> 1.45: a never-true-cfg test is not a test (#6293).
    // 1.45 -> 1.46: seam owner call shape and constant value context (#5357).
    // 1.46 -> 1.47: constant-row table loops run their assertion (#5328).
    // 1.47 -> 1.48: table-row cells feed boundary pairing (#5328).
    // 1.48 -> 1.49: same-file macro_rules! test generators (#5334).
    // 1.49 -> 1.50: contradiction-activated tests lose activation credit (#7007).
    // 1.50 -> 1.51: evidence carries the producer contradiction count.
    // 1.51 -> 1.52: consumed calls emit no call_presence seam (#6677).
    // 1.52 -> 1.53: whole-value field pins (RIPR-SPEC-0225).
    // 1.53 -> 1.54: check-helper assertions admitted and paired (#6482).
    // 1.54 -> 1.55: seam IDs hash the line-ending-normalized logical
    // offset (#7203); a warm CRLF-checkout entry carries the
    // byte-spelling-shifted ID and must cold-recompute.
    // 1.55 -> 1.56: integration-target check helpers credited (#7125).
    // 1.56 -> 1.57: nested-member autotest helpers credited (#7125).
    // 1.57 -> 1.58: nested-package helpers require Cargo membership
    // so an excluded package cannot stay exposed (#7125).
    // 1.58 -> 1.59: harness=false integration helpers stay uncredited
    // (#7125).
    // 1.59 -> 1.60: test=false integration helpers stay uncredited
    // (#7125).
    // 1.60 -> 1.61: Production integration helpers without assert_eq!
    // stay uncredited (#7125).
    // 1.61 -> 1.62: returned-ledger witness and observer limitation.
    // 1.62 -> 1.63: exact fallible literal-check receipt (#4478).
    // 1.63 -> 1.64: trait-dispatch reach scoped per trait (#5577).
    // 1.64 -> 1.65: #[tokio::test] owner-return pins (#5040).
    // 1.65 -> 1.66: #[rstest] case-table owner-return pins.
    // 1.66 -> 1.67: #[rstest] fixture owner-return pins (#6578).
    // 1.67 -> 1.69: expect-test inline pins and format! tails (#6578);
    // 1.68 is allocated to #7828.
    // 1.69 -> 1.70: combine JSON and expect-test/format evidence.
    // 1.70 -> 1.71: unchanged closures in returned tails (#6578).
    // 1.71 -> 1.72: string colons mint no field probe (#6578).
    // 1.72 -> 1.73: retain match-head coverage after the colon repair.
    // 1.73 -> 1.74: accepted-Err guarded-match pins (RIPR-SPEC-0175).
    // 1.74 -> 1.75: literal variant-field patterns pin the field (#6578).
    // 1.75 -> 1.76: compose both independently allocated 1.75 semantics (#7818).
    // 1.76 -> 1.77: same-line returned comparisons gain a real sink (#8042).
    // 1.77 -> 1.78: verified expect_file golden comparisons pin (#6578).
    // 1.78 -> 1.79: early error-variant pins and payload witness (#7063).
    // 1.79 -> 1.80: compose golden-file pins, early error-variant pins
    // and returned-element field pins (RIPR-SPEC-0225 decision 9); no
    // standalone 1.79 is reusable.
    // 1.81 -> 1.82: field-selector limitation metadata (#8479).
    // 1.82 -> 1.83: canonical direct-record field match selection (#5500).
    // 1.83 -> 1.84: check-helper argument pins (RIPR-SPEC-0197).
    // 1.84 -> 1.85: call-fact budget withholding (#8600).
    // 1.85 -> 1.86: cached observed-value test file (#8948).
    // 1.86 -> 1.87: module-motion target identity and private relation evidence (#4680).
    // 1.87 -> 1.88: the `debug_assert_eq!` profile limit (#8051).
    // 1.88 -> 1.89: mock call counts observe a guard's side flip (RIPR-SPEC-0305).
    // 1.89 -> 1.90: joined `tokio::spawn` assertions pin the owner (RIPR-SPEC-0197).
    // 1.90 -> 1.91: a literal skip list lends the rows its guard lets through (RIPR-SPEC-0229).
    // 1.91 -> 1.92: caller-loop selector limit (RIPR-SPEC-0240, #5503).
    // 1.92 -> 1.93: write-only `Display::fmt` pinned by `to_string()` (RIPR-SPEC-0297, #9608).
    // 1.93 -> 1.94: fixture-receiver and recording-double limits (RIPR-SPEC-0240, #9609, #9610).
    // 1.94 -> 1.95: local macro wrapper beside a proximity oracle (RIPR-SPEC-0120, #7089).
    // 1.95 -> 1.96: pinned-shape limit (RIPR-SPEC-0240, #9440).
    // 1.96 -> 1.97: effect assertions require execution admission (#8927).
    // 1.97 -> 1.98: typed function-pointer owner pins (#9478).
    // 1.98 -> 1.99: one-line `else if` ladder tail (#9630).
    // 1.99 -> 1.100: equal-valued arms leave the first condition without a sink (#9843).
    // 1.100 -> 1.101: macro_rules! test tables index one test per row (#6925).
    // 1.101 -> 1.102: equal-valued arms of a rustfmt-layout chain (#10134).
    // 1.102 -> 1.103: cross-file macro_rules! test tables (#6925).
    // 1.103 -> 1.104: loop-accumulator update credit (#6485).
    // 1.104 -> 1.105: exported macro tables named by path (#10298).
    // 1.104 -> 1.106: table-driven loop-accumulator pin (#6485).
    // 1.106 -> 1.108: literal-row `#[test_case]` bodies (#10190); 1.107 is #10298's.
    // 1.108 -> 1.109: indirect-owner limit and `cfg_attr` test (RIPR-SPEC-0240).
    // 1.110 -> 1.111: polling-helper owner pin (RIPR-SPEC-0197, #9478).
    // 1.111 -> 1.112: arrow-separated macro table rows (#10298).
    // 1.112 -> 1.113: arrow-row oracles (RIPR-SPEC-0231 rule 9, #9619).
    // 1.113 -> 1.114: call-in-term accumulator (RIPR-SPEC-0360, #9478).
    // 1.114 -> 1.115: arrow row inputs substituted (RIPR-SPEC-0231 rule 9, #10797).
    // 1.115 -> 1.116: rebound let literal is not the argument (#10819).
    // 1.116 -> 1.117: whole suffixed decimal arguments feed repository activation (#10839).
    // 1.117 -> 1.118: scope-end carrier for a standard Drop (#10814).
    // 1.118 -> 1.119: direct boolean boundary owner grip (RIPR-SPEC-0197, #8610).
    // 1.119 -> 1.120: literal-only fold and sole-glob reach (#10479).
    // 1.120 -> 1.121: Display placeholder-edit refusal (#9836).
    // 1.121 -> 1.122: foreign embedded-type equality reading (#10684).
    // 1.122 -> 1.123: return/error matches! execution admission.
    // 1.123 -> 1.124: nested expected-macro limit (#9644) and the
    // proof-harness source role (RIPR-SPEC-0367).
    // 1.124 -> 1.125: `verus!` region limit and verification-prelude glob
    // credit (RIPR-SPEC-0369, #11703).
    // 1.125 -> 1.126: self-closed `if` statement tail (#10880).
    // 1.126 -> 1.127: those prelude globs keep assertion credit only for
    // audited locked versions (RIPR-SPEC-0369).
    // 1.127 -> 1.128: imported unit-variant receiver (#8782).
    // 1.128 -> 1.129: identical-arms predicate seam propagation (#12053).
    // 1.129 -> 1.131: an exact pin of the variant a changed error arm
    // removed is credited when its input selects that arm (#12110).
    // 1.131 -> 1.132: by-value receiver field writes are not confirmed by
    // the caller's unmoved binding (#12061).
    // 1.132 -> 1.133: proximity assertions pinning another function (#12060).
    // 1.133 -> 1.134: an assertion that pins another function through a
    // local it reads no longer confirms the arm (#12056).
    // 1.134 -> 1.135: a consumed `match` value remaps the arm result (#12143).
    // 1.135 -> 1.136: inline unwrap_err variant pin (#12266).
    // 1.136 -> 1.137: indirect-owner item scope decisions (#10162).
    // 1.137 -> 1.138: adapter-fed Err refusal (#12359).
    // 1.138 -> 1.139: table-row quoted words no longer hide the route (#12253).
    // 1.139 -> 1.140: claims payload-equality owner pin (#12304).
    // 1.140 -> 1.141: comments inside table-test callbacks no longer demote the row (#12494).
    // 1.141 -> 1.142: default-feature cfg gates register doctests (#12230).
    // 1.142 -> 1.143: adapter-fed Err is a relation (#12610).
    // 1.143 -> 1.144: file-backed snapshot with no committed `.snap` (#12189).
    // 1.144 -> 1.145: returned-value seams refuse another function's oracle (#12671).
    // 1.145 -> 1.146: shadowed bare snapshot macro (#12720).
    // 1.146 -> 1.147: multi-line claims payload-equality nomination (#12394).
    // 1.147 -> 1.148: an exact error-variant pin is no oracle on an Ok-value seam (#12722).
    // 1.148 -> 1.149: enclosing cfg gates on a doctest (#12453).
    // 1.149 -> 1.150: a pinned literal neither owner version returns does not credit (#12716).
    // 1.150 -> 1.151: renamed assertion-macro imports name the macro limit (#12779).
    // 1.151 -> 1.152: a tuple `.0` pin credits the changed `T(e)` tail (#12796).
    // 1.152 -> 1.153: bounded `.map(owner)` chains credit via the owner pin (#9478).
    // 1.153 -> 1.154: a bare `assert_matches!` around an inherent owner call reads the unplaced receiver withhold (#10666).
    // 1.154 -> 1.155: macro-generated tests borrow invocation-site name scopes only when the expansion declares nothing (#12320).
    // 1.155 -> 1.156: different-arm error pin is one fact in every view (#12733, #12734).
    // 1.156 -> 1.157: the audit credits claims payload equality via the owner pin (#12394).
    // 1.157 -> 1.158: `.map(owner)` chain credits at the first visible input (#12841).
    // 1.158 -> 1.159: boundary and oracle must be paired in the same test (#7490).
    // 1.159 -> 1.160: both independent predecessor semantics must be invalidated.
    // 1.160 -> 1.161: unread external collection-observer interception.
    // 1.158 -> 1.159: cloned callbacks cannot borrow plain-helper oracles (#13219).
    // 1.159 -> 1.160: assertion call-kind identity separates same-named owners (#12234).
    // Composed main and successor invalidate both predecessor branches.
    // 1.160 -> 1.161: unresolved field snapshots cannot remain marker-free (#13278).
    // 1.161 -> 1.162: computed local operands are not predicate boundaries (#12981).
    // 1.162 -> 1.163: a sibling-variant error pin reads weak in the record, as in the stage (#12836).
    // 1.163 -> 1.164: a placed bare `assert_matches!` names the unread-macro limit (#12829).
    // 1.164 -> 1.165: a sibling-variant guarded match reads weak in the record (#12897).
    // 1.163 -> 1.164: predicate-boundary facts carry the concrete drafted
    // boundary assertion (agent-efficiency study tweak #4).
    // 1.166 -> 1.167: a drop-in assertion import names the unverifiable-macro limit (#12886).
    // 1.167 -> 1.168: typed missing-discriminator shape (#12414).
    // 1.169 -> 1.170: positive Err-enclosing allowlist (#12474).
    // 1.170 -> 1.171: cross-file forwarding wrapper names the limit (#12886).
    // 1.171 -> 1.172: multiline Python receiver rebindings withhold protocol-entry credit (#9992).
    // 1.172 -> 1.173: `#[async_std::test]` owner-return pins (#5040).
    // 1.173 -> 1.174: local-bound proximity pin (#12264).
    // 1.174 -> 1.175: adapter-replaced error-read refusal (#12610).
    // 1.175 -> 1.176: claims field-construction pin; field value neither version computes (#12394, #12864).
    // 1.176 -> 1.177: multiline receiver rebindings rejudged (#9992).
    // 1.177 -> 1.178: per-byte slice-counter boundary credit (#5346, #12641).
    // 1.178 -> 1.180: logical-or is not closure syntax in a propagation witness (#14326).
    // 1.180 -> 1.181: success-only assertions leave the failure seam undiscriminated (#12757).
    // 1.181 -> 1.182: a same-module reader of a module-level const gains a reader entry (#13592).
    // 1.182 -> 1.183: typed boundary-input activation summary (#14951).
    // 1.183 -> 1.184: rebound std macro names refuse invocation scopes (#12852).
    // 1.185 -> 1.187: attribute-macro generated tests refuse invocation scopes (#12857).
    // 1.187 -> 1.189: std-rooted imports keep invocation scopes (#12876).
    // 1.188 / 0.190 is left for #13041.
    // 1.189 -> 1.191: env!-reading wrappers forward helper results (#10357).
    // 1.190 / 0.192 is left for #13041.
    // 1.191 -> 1.192: manifest-rebound std/core assertion roots read unknown (#10150); 1.190 is left for #13041.
    // 1.192 -> 1.193: owner calls only an untrusted inner macro holds read unknown (#16188).
    // 1.193 -> 1.194: a for over any non-empty array runs its assertion (#14116).
    // 1.194 -> 1.195: owner-result locals only an untrusted inner macro uses read unknown (#16192).
    // 1.195 -> 1.196: a propagated fallible check helper lends its assertion (#14116).
    // 1.196 -> 1.197: chained owner-result locals only an untrusted inner macro uses read unknown (#16219).
    // 1.197 -> 1.198: a discarded owner call is not a free observation beside a macro-held call (#16258).
    // 1.198 -> 1.199: include_str!/include_bytes! wrappers forward their helper result (#10357).
    // 1.199 -> 1.200: matches! or-patterns of values read weak (#16286).
    // 1.200 -> 1.201: nested-block renames settle in a test's own module file (#16277).
    // 1.201 -> 1.202: assert_eq!(matches!(..), true) follows its pattern (#16290).
    // 1.202 -> 1.204: a test-local binder of the name withholds direct credit (#14552).
    // 1.204 -> 1.205: a compared bool local follows its initializer (#16296).
    // 1.205 -> 1.206: an audited qualified logging macro is transparent (#10357).
    // 1.206 -> 1.207: constructed trait receivers and by-value twins (#15956, #15428).
    // 1.207 -> 1.208: an audited qualified value macro is transparent (#10357).
    // 1.208 -> 1.209: a standard trait method at an earlier probing step (#16040).
    // 1.209 -> 1.210: an imported serde_json json! is transparent (#10357).
    // 1.210 -> 1.211: an imported anyhow! is transparent (#10357).
    // 1.211 -> 1.212: block arms that read a parameter do not rebind it (#10357).
    // 1.212 -> 1.213: a type parameter shadows a same-spelled module helper (#12891).
    // 1.213 -> 1.214: bare imported logging macros forward (#16420).
    // 1.214 -> 1.215: item macros naming serde_json refuse json! credit (#16388).
    // 1.215 -> 1.216: source-bound failed property verification is an opaque repo limit (#10864).
    // 1.216 -> 1.217: rootless groups and bare-invocation body scoping (#16388).
    // 1.217 -> 1.218: receiver kinds read after generics (#16352);
    // the history-sync branch independently composed its import at 1.218.
    // 1.218 -> 1.219: verified calls of unrequested names stay known (#16462).
    // 1.219 -> 1.220: an unselected match arm reads activation unknown (#15359).
    // 1.219 -> 1.222: join both 1.218 meanings with swarm main (#16016).
    // 1.223 -> 1.224: expect-test fallback comparisons require their macro receiver (#7878).
    // 1.224 -> 1.225: producer-owned reach limit survives cache round trip (#5492).
    // 1.225 -> 1.226: src/bin files are macro-visibility crate roots (#10298).
    // 1.226 -> 1.228: repo field seams credit bounded whole-value pins (#7894).
    // 1.228 -> 1.229: manifest-named targets are macro-visibility crate roots (#10298).
    // 1.228 -> 1.229 (history-sync join): join the import composition with swarm main (#16016).
    // 1.229 -> 1.230 (history-sync join): the joined tree took a fresh number (#16016).
    // 1.229 -> 1.230: a path-qualified pin is read as unpinned and a peeled
    // bool payload is compared (#16400).
    // 1.230 -> 1.231: bare-name return tails reach the return sink (#13037).
    // 1.231 -> 1.232: the joined tree took a fresh number (#16016).
    // 1.231 -> 1.233: type-qualified import-path affinity for impl owners (#16523).
    // 1.237 -> 1.238: an `#[ignore]`d test selects no match arm (#16942).
    // 1.238 -> 1.239: a check-helper literal can activate a repo match arm (#16469).
    // 1.239 -> 1.240: the fold reads casts and record-parameter fields (#14840).
    // 1.240 -> 1.241: a seam takes only the arm its column sits in (#16945).
    // 1.241 -> 1.243: a selected enum-variant arm starts a repair (#11111).
    // 1.243 -> 1.248: a tuple-element return is evaluated (#17430).
    // 1.248 -> 1.253: an inline-module import names a wrapper's limit (#12886).
    assert_eq!(CACHE_SCHEMA_VERSION, "1.254");
    // 1.168 -> 1.169: plain `assert_eq!` literal withhold in the audit (#13005).
    // 0.12 -> 0.13 through 0.14 / 0.15 / 0.16 / 0.17 / 0.18: same
    // #3731 semantic transition as the outer classified-seam cache,
    // for the sharded and compact envelopes.
    // 0.18 (sharded) / 0.19 (compact): the #3727 Slice A shadow
    // authority transition — same semantic transition as the outer
    // classified-seam cache.
    // 0.19 (sharded) / 0.20 (compact): the #3766 comment-literal
    // exclusion — same semantic transition as the outer
    // classified-seam cache.
    // 0.20 (sharded) / 0.21 (compact): named-constant boundary
    // resolution — same semantic transition as the outer cache.
    // 0.21 (sharded) / 0.22 (compact): Rust nesting budget refusal —
    // same semantic transition as the outer cache.
    // 0.22 (sharded) / 0.23 (compact): typed semantic-body integrity
    // (#4382).
    // 0.23 (sharded) / 0.24 (compact): BOM / non-UTF-8 decoding (#4597).
    // 0.24 (sharded) / 0.24 (compact): #4576 Integration proposals
    // persist on full classified evidence only; compact stays empty.
    // 0.25 (sharded) / 0.25 (compact): function impl context (#4558).
    // 0.26 (sharded) / 0.26 (compact): owner-return pins (#4478) —
    // same semantic transition as the outer cache.
    // 0.28 -> 0.29: same combined semantic transition as the outer cache.
    // 0.35 -> 0.36: same related-test table body as the outer cache.
    // 0.36 -> 0.37: same unresolved-reach transition as the outer cache.
    // 0.37 -> 0.38: same weak-grip activation transition as the outer cache.
    // 0.38 -> 0.39: same bool-owner pin transition as the outer cache.
    // 0.40: same combined terminal guard transition as the outer cache.
    // 0.41: same balanced terminal guard transition as the outer cache.
    // 0.39 -> 0.40: same statically-contradicted-exact-value transition
    // as the outer cache (#6026).
    // 0.44: same combined #5713/#6701 transition as full 1.38.
    // 0.45 -> 0.46: seams gain optional span geometry (#5336).
    // 0.47: same #6673/#6695 transition as full 1.41.
    // 0.47 -> 0.48: same unresolved-boundary-input transition as 1.42.
    // 0.48 -> 0.49: same #6914 transition as full 1.43.
    // 0.50 -> 0.51: same #6293 transition as full 1.45.
    // 0.51 -> 0.52: same owner call shape transition as the outer cache.
    // 0.52 -> 0.53: same constant-row table transition as full 1.47.
    // 0.53 -> 0.54: same table-row boundary input transition as full 1.48.
    // 0.54 -> 0.55: same macro-generated test transition as the outer cache.
    // 0.55 -> 0.56: same contradiction-activation transition as full 1.50 (#7007).
    // 0.56 -> 0.57: same producer contradiction count as full 1.51.
    // 0.57 -> 0.58: same consumed-call transition as full 1.52 (#6677).
    // 0.58 -> 0.59: same RIPR-SPEC-0225 transition as full 1.53.
    // 0.59 -> 0.60: same #6482 transition as full 1.54.
    // 0.60 -> 0.61: same line-ending-normalized seam-ID transition as
    // full 1.55 (#7203).
    // 0.61 -> 0.62: same #7125 transition as full 1.56.
    // 0.62 -> 0.63: same nested-member transition as full 1.57.
    // 0.63 -> 0.64: same nested-package membership gate as full 1.58.
    // 0.64 -> 0.65: same harness=false refusal as full 1.59.
    // 0.65 -> 0.66: same test=false refusal as full 1.60.
    // 0.66 -> 0.67: same assert_eq!-only Production helper gate as
    // full 1.61.
    // 0.67 -> 0.68: same partial returned-ledger evidence as full 1.62.
    // 0.68 -> 0.69: same literal-check receipt as full 1.63.
    // 0.69 -> 0.70: same trait-dispatch scoping as the outer cache.
    // 0.70 -> 0.71: same #[tokio::test] admission as full 1.65.
    // 0.71 -> 0.72: same #[rstest] case-table admission as full 1.66.
    // 0.72 -> 0.73: same #[rstest] fixture admission as full 1.67.
    // 0.73 -> 0.75: same evidence as full 1.69 (0.74 is #7828's).
    // 0.75 -> 0.76: composed evidence as full 1.70.
    // 0.76 -> 0.77: same evidence as full 1.71.
    // 0.77 -> 0.78: same evidence as full 1.72.
    // 0.78 -> 0.79: same composed evidence as full 1.73.
    // 0.79 -> 0.80: same evidence as full 1.74.
    // 0.80 -> 0.81: same evidence as full 1.75.
    // 0.81 -> 0.82: same composed evidence as full 1.76 (#7818).
    // 0.82 -> 0.83: same returned-comparison evidence as full 1.77.
    // 0.83 -> 0.84: same golden-file pin evidence as full 1.78.
    // 0.84 -> 0.85: same early error-variant pins as full 1.79 (#7063).
    // 0.85 -> 0.86: same composed golden-file, early error-variant and
    // returned-element field pins as full 1.80.
    // 0.92 -> 0.93: same module-motion evidence as full 1.87 (#4680).
    // 0.93 -> 0.94: the cache body carries `statically_contradicted_related_tests`.
    // 0.94 -> 0.95: same `debug_` assertion limit as full 1.88 (#8051).
    // 0.95 -> 0.96: same mock call-count evidence as full 1.89.
    // 0.96 -> 0.97: same spawned-task assertion pins as full 1.90.
    // 0.97 -> 0.98: same skip-guarded table rows as full 1.91.
    // 0.98 -> 0.99: same caller-loop selector limit as full 1.92.
    // 0.99 -> 0.100: same Display string pin as full 1.93.
    // 0.100 -> 0.101: same fixture-receiver and recording-double limits as full 1.94.
    // 0.101 -> 0.102: same local-macro wrapper limit as full 1.95.
    // 0.102 -> 0.103: same pinned-shape limit as full 1.96.
    // 0.103 -> 0.104: same effect assertion admission as full 1.97 (#8927).
    // 0.104 -> 0.105: same typed function-pointer pins as full 1.98.
    // 0.105 -> 0.106: same one-line ladder tail as full 1.99.
    // 0.106 -> 0.107: same equal-arm sink limit as full 1.100.
    // 0.107 -> 0.108: same macro table tests as full 1.101 (#6925).
    // 0.108 -> 0.109: same multi-line equal-arm sink limit as full 1.102.
    // 0.109 -> 0.110: same cross-file macro tables as full 1.103 (#6925).
    // 0.110 -> 0.111: same loop-accumulator update as full 1.104 (#6485).
    // 0.111 -> 0.112: same exported macro tables as full 1.105 (#10298).
    // 0.111 -> 0.113: same table-driven loop-accumulator pin as full 1.106.
    // 0.113 -> 0.115: same `#[test_case]` transition as the outer cache.
    // 0.115 -> 0.116: same indirect-owner limit and `cfg_attr` test as full 1.109.
    // 0.117 -> 0.118: same polling-helper owner pin as full 1.111.
    // 0.118 -> 0.119: same arrow-row transition as full 1.112.
    // 0.119 -> 0.120: same arrow-row oracle as full 1.113.
    // 0.120 -> 0.121: same call-in-term accumulator as full 1.114.
    // 0.121 -> 0.122: same row-input oracle as full 1.115.
    // 0.122 -> 0.123: same rebound-let rule as full 1.116.
    // 0.123 -> 0.124: same suffixed decimal argument values as full 1.117.
    // 0.124 -> 0.125: same scope-end carrier as full 1.118.
    // 0.125 -> 0.126: same boolean boundary grip as full 1.119 (#8610).
    // 0.126 -> 0.127: same literal fold and sole-glob reach as full 1.120.
    // 0.127 -> 0.128: same Display placeholder-edit refusal as full 1.121.
    // 0.128 -> 0.129: same foreign embedded-type reading as full 1.122.
    // 0.129 -> 0.130: same matches! admission as full 1.123.
    // 0.130 -> 0.131: same nested expected-macro limit as full 1.124 (#9644).
    // 0.131 -> 0.132: same `verus!` region limit as full 1.125 (RIPR-SPEC-0369).
    // 0.132 -> 0.133: same self-closed `if` rule as full 1.126.
    // 0.133 -> 0.134: same imported-variant receiver as full 1.127 (#8782).
    // 0.134 -> 0.135: same identical-arms propagation rule as full 1.129.
    // 0.135 -> 0.136: same by-value receiver field-write rule as full 1.132.
    // 0.136 -> 0.137: same proximity rule as full 1.133 (#12060).
    // 0.137 -> 0.138: same inline unwrap_err pin as full 1.136 (#12266).
    // 0.138 -> 0.139: same indirect-owner item scope decisions as full 1.137 (#10162).
    // 0.139 -> 0.140: same adapter-fed Err refusal as full 1.138 (#12359).
    // 0.140 -> 0.141: same table-row quoted-word rule as full 1.139 (#12253).
    // 0.141 -> 0.142: same claims payload-equality pin as full 1.140 (#12304).
    // 0.142 -> 0.143: same table-callback comment rule as full 1.141 (#12494).
    // 0.143 -> 0.144: same default-feature doctest rule as full 1.142 (#12230).
    // 0.144 -> 0.145: same adapter-fed Err relation as full 1.143 (#12610).
    // 0.145 -> 0.146: same missing-snapshot rule as full 1.144 (#12189).
    // 0.146 -> 0.147: same returned-value refusal as full 1.145 (#12671).
    // 0.147 -> 0.148: same shadowed-macro rule as full 1.146 (#12720).
    // 0.148 -> 0.149: same multi-line claims nomination as full 1.147 (#12394).
    // 0.149 -> 0.150: same error-pin refusal as full 1.148 (#12722).
    // 0.150 -> 0.151: same enclosing-cfg doctest rule as full 1.149 (#12453).
    // 0.151 -> 0.152: same neither-version literal refusal as full 1.150 (#12716).
    // 0.152 -> 0.153: same renamed-assertion-import limit as full 1.151 (#12779).
    // 0.153 -> 0.154: same tuple-projection pin as full 1.152 (#12796).
    // 0.154 -> 0.155: same path-value crediting as full 1.153 (#9478).
    // 0.155 -> 0.156: same unplaced `assert_matches!` withhold as full 1.154 (#10666).
    // 0.156 -> 0.157: same generated-test invocation-scope rule as full 1.155 (#12320).
    // 0.157 -> 0.158: same different-arm error-pin rule as full 1.156 (#12733, #12734).
    // 0.158 -> 0.159: same audit claims-payload crediting as full 1.157 (#12394).
    // 0.159 -> 0.160: same all-input visibility rule as full 1.158 (#12841).
    // 0.160 -> 0.161: same boundary-oracle pairing as full 1.159 (#7490).
    // 0.161 -> 0.162: compose both independent semantic generations.
    // 0.162 -> 0.163: same external-observer refusal as full 1.161.
    // 0.160 -> 0.161: same cloned-callback withholding as full 1.159 (#13219).
    // 0.161 -> 0.162: same assertion call-kind identity as full 1.160 (#12234).
    // 0.162 -> 0.163: same field-snapshot limitation as full 1.161 (#13278).
    // 0.163 -> 0.164: same computed-local rule as full 1.162 (#12981).
    // 0.164 -> 0.165: same sibling-variant error-pin grade as full 1.163 (#12836).
    // 0.165 -> 0.166: same placed `assert_matches!` limit as full 1.164 (#12829).
    // 0.166 -> 0.167: same sibling-variant guarded-match grade as full 1.165 (#12897).
    // 0.167 -> 0.168: same drafted-boundary-assertion transition as full 1.166.
    // 0.168 -> 0.169: same drop-in import limit as full 1.167 (#12886).
    // 0.169 -> 0.170: same typed missing-discriminator shape as full 1.168 (#12414).
    // 0.171 -> 0.172: same positive Err-enclosing rule as full 1.170 (#12474).
    // 0.172 -> 0.173: same cross-file wrapper limit as full 1.171 (#12886).
    // 0.173 -> 0.174: same multiline receiver binding refusal as full 1.172 (#9992).
    // 0.174 -> 0.175: same async_std test admission as full 1.173 (#5040).
    // 0.175 -> 0.176: same local-bound proximity pin as full 1.174 (#12264).
    // 0.176 -> 0.177: same adapter-replaced refusal as full 1.175 (#12610).
    // 0.177 -> 0.178: same claims field-construction pin as full 1.176 (#12394, #12864).
    // 0.178 -> 0.179: same multiline receiver rejudgment as full 1.177 (#9992).
    // 0.179 -> 0.180: same slice-counter boundary credit as full 1.178 (#5346, #12641).
    // 0.180 -> 0.182: same logical-or field witness as full 1.180 (#14326).
    // 0.182 -> 0.183: same failure-seam success-only refusal as full 1.181 (#12757).
    // 0.183 -> 0.184: same module-const reader entry as full 1.182 (#13592).
    // 0.184 -> 0.185: same typed boundary-input summary as full 1.183 (#14951).
    // 0.185 -> 0.186: same invocation-scope refusal as full 1.184 (#12852).
    // 0.187 -> 0.189: same attribute-macro scope refusal as full 1.187 (#12857).
    // 1.186 / 0.188 is left for #13041.
    // 0.189 -> 0.191: same std-rooted import exemption as full 1.189 (#12876).
    // 0.191 -> 0.193: same env!-reading wrapper forwarding as full 1.191 (#10357).
    // 0.193 -> 0.194: same manifest-rebound assertion root as full 1.192 (#10150).
    // 0.194 -> 0.195: same macro-held owner call as full 1.193 (#16188).
    // 0.195 -> 0.196: same non-empty array loop execution as full 1.194 (#14116).
    // 0.196 -> 0.197: same macro-held owner-result local as full 1.195 (#16192).
    // 0.197 -> 0.198: same propagated fallible check helper as full 1.196 (#14116).
    // 0.198 -> 0.199: same chained owner-result local as full 1.197 (#16219).
    // 0.199 -> 0.200: same discarded owner call as full 1.198 (#16258).
    // 0.200 -> 0.201: same include-reading wrapper forwarding as full 1.199 (#10357).
    // 0.201 -> 0.202: same or-pattern oracle reading as full 1.200 (#16286).
    // 0.202 -> 0.203: same file-module nested-block rename as full 1.201 (#16277).
    // 0.203 -> 0.204: same compared-pattern oracle reading as full 1.202 (#16290).
    // 0.204 -> 0.206: same local-binder refusal as full 1.204 (#14552).
    // 0.206 -> 0.207: same compared-bool-local oracle reading as full 1.205 (#16296).
    // 0.207 -> 0.208: same audited logging-wrapper forwarding as full 1.206 (#10357).
    // 0.208 -> 0.209: same constructed trait receiver reading as full 1.207 (#15956).
    // 0.209 -> 0.210: same audited value-macro wrapper forwarding as full 1.208 (#10357).
    // 0.210 -> 0.211: same standard trait rival reading as full 1.209 (#16040).
    // 0.211 -> 0.212: same imported json! wrapper forwarding as full 1.210 (#10357).
    // 0.212 -> 0.213: same imported anyhow! wrapper forwarding as full 1.211 (#10357).
    // 0.213 -> 0.214: same block-arm parameter reading as full 1.212 (#10357).
    // 0.214 -> 0.215: same type-parameter-shadowed helper reading as full 1.213 (#12891).
    // 0.215 -> 0.216: same bare logging import route as full 1.214 (#16420).
    // 0.216 -> 0.217: same json item-macro refusal as full 1.215 (#16388).
    // 0.217 -> 0.218: same provider-failure limitation as full 1.216 (#10864).
    // 0.218 -> 0.219: same rootless-group and body-scope reading as full 1.217 (#16388).
    // 0.219 -> 0.220: same receiver kind reading after generics as full 1.218 (#16352);
    // the history-sync branch independently matched its composed import at 0.220.
    // 0.220 -> 0.221: same transparent-context scan as full 1.219 (#16462).
    // 0.221 -> 0.222: same unselected match-arm reading as full 1.220 (#15359).
    // 0.221 -> 0.224: match joined full 1.222 (#16016).
    // 0.225 -> 0.226: same expect-test fallback classification as full 1.224 (#7878).
    // 0.226 -> 0.227: same producer-owned reach limit as full 1.225 (#5492).
    // 0.227 -> 0.228: same binary-root macro visibility as full 1.226 (#10298).
    // 0.228 -> 0.230: same whole-value repo field rule as full 1.228 (#7894).
    // 0.230 -> 0.231: same manifest-named-root macro visibility as full 1.229 (#10298).
    // 0.230 -> 0.231 (history-sync join): match joined full 1.229 (#16016).
    // 0.231 -> 0.232 (history-sync join): the joined tree took a fresh number (#16016).
    // 0.231 -> 0.232: same path-qualified pin and peeled bool payload
    // reading as full 1.230 (#16400).
    // 0.232 -> 0.233: same bare-name return tail rule as full 1.231 (#13037).
    // 0.233 -> 0.234: same joined-tree rule as full 1.232 (#16016).
    // 0.233 -> 0.235: same type-qualified import-path affinity as full 1.233 (#16523).
    // 0.239 -> 0.240: same ignored-test arm reading as full 1.238 (#16942).
    // 0.240 -> 0.241: same check-helper arm selection as full 1.239 (#16469).
    // 0.241 -> 0.242: same cast and record-field fold as full 1.240 (#14840).
    // 0.242 -> 0.243: same seam-column arm reading as full 1.241 (#16945).
    // 0.243 -> 0.245: same variant-arm repair start as full 1.243 (#11111).
    // 0.245 -> 0.250: same tuple-element return evaluation as full 1.248 (#17430).
    // 0.250 -> 0.255: same inline-module wrapper import as full 1.253 (#12886).
    assert_eq!(SHARDED_CLASSIFIED_SEAM_CACHE_SCHEMA_VERSION, "0.256");
    assert_eq!(COMPACT_CLASSIFIED_SEAM_CACHE_SCHEMA_VERSION, "0.256");
    // 0.170 -> 0.171: same plain `assert_eq!` literal withhold as full 1.169 (#13005).
}

#[test]
fn file_fact_generation_before_property_quarantine_is_a_miss() -> Result<(), String> {
    use crate::analysis::syntax::{RaRustSyntaxAdapter, RustSyntaxAdapter};
    let scratch = integrity_scratch("property-quarantine-generation")?;
    let cache = RepoFileFactCache::at_dir(scratch.0.clone());
    let file = Path::new("src/property.rs");
    let source = "macro_rules! proptest { ($($t:tt)*) => {} }\nproptest! { #[test] fn phantom() { assert_eq!(gate(10), true); } }";
    let current_facts = RaRustSyntaxAdapter.summarize_file(file, source)?;
    assert!(current_facts.tests.is_empty());
    assert_eq!(current_facts.unresolved_property_macros.len(), 1);
    let mut old_facts = current_facts.clone();
    let invented = RaRustSyntaxAdapter
        .summarize_file(file, "#[test] fn phantom() { assert_eq!(gate(10), true); }")?;
    old_facts.tests = invented.tests;
    old_facts.functions = invented.functions;
    old_facts.unresolved_property_macros.clear();
    let current_key = RepoFileFactCacheKey::new(file, source.as_bytes());
    for predecessor in ["1.15", "1.16"] {
        let old_key = RepoFileFactCacheKey {
            schema_version: predecessor.to_string(),
            ..current_key.clone()
        };
        cache.store_file_facts(&old_key, &old_facts)?;
        assert!(matches!(cache.load_file_facts(&old_key), CacheLoad::Hit(_)));
        assert!(matches!(
            cache.load_file_facts(&current_key),
            CacheLoad::Miss
        ));
    }
    cache.store_file_facts(&current_key, &current_facts)?;
    match cache.load_file_facts(&current_key) {
        CacheLoad::Hit(facts) => assert_eq!(facts, current_facts),
        other => return Err(format!("quarantined facts did not round trip: {other:?}")),
    }
    Ok(())
}

#[test]
fn file_fact_store_compacts_bytes_without_changing_legacy_admission() -> Result<(), String> {
    use crate::analysis::syntax::{RaRustSyntaxAdapter, RustSyntaxAdapter};
    let scratch = integrity_scratch("compact-file-facts")?;
    let cache = RepoFileFactCache::at_dir(scratch.0.clone());
    // Production and tests: the fixture needs both functions and tests. The
    // test file's leading lib-test area gate (#17707) is an inner attribute,
    // which is not valid after the production items, so it is left out.
    let macros = format!(
        "{}{}",
        include_str!("../classify/macro_item_names.rs"),
        include_str!("../classify/macro_item_names/tests.rs")
            .lines()
            .filter(|line| !line.starts_with("#![cfg(not(ripr_lib_test_skip"))
            .collect::<Vec<_>>()
            .join("\n")
    );
    let samples = [
        ("src/empty.rs", ""),
        (
            "src/unicode.rs",
            "pub fn café() -> &'static str { \"line\\n\\\"quoted\\\"\" }\n#[test] fn check() { assert_eq!(café(), \"line\\n\\\"quoted\\\"\"); }\n",
        ),
        ("src/macros.rs", macros.as_str()),
    ];
    let mut stored_bytes = 0;
    let mut legacy_bytes = 0;
    for (file, source) in samples {
        let file = Path::new(file);
        let facts = RaRustSyntaxAdapter.summarize_file(file, source)?;
        if !source.is_empty() {
            assert!(
                !facts.functions.is_empty(),
                "fixture must contain functions"
            );
            assert!(!facts.tests.is_empty(), "fixture must contain tests");
        }
        let key = RepoFileFactCacheKey::new(file, source.as_bytes());
        let envelope = FileFactCacheEnvelope::new(key.clone(), facts.clone());
        let legacy =
            serde_json::to_vec_pretty(&checksummed_body(&envelope, envelope.expected_digest()?))
                .map_err(|err| err.to_string())?;
        cache.store_file_facts(&key, &facts)?;
        let entry = cache.entry_path(&key);
        let stored = std::fs::read(&entry).map_err(|err| err.to_string())?;
        // The stored entry frames its digest ahead of the body (#9216);
        // folded back in, it equals the legacy embedded-digest entry.
        let (digest_line, stored_body) = stored
            .iter()
            .position(|byte| *byte == b'\n')
            .map(|sep| (&stored[..sep], &stored[sep + 1..]))
            .ok_or("stored entry must carry a digest line")?;
        assert_eq!(digest_line, envelope.expected_digest()?.as_bytes());
        let mut stored_value: serde_json::Value =
            serde_json::from_slice(stored_body).map_err(|err| err.to_string())?;
        let legacy_value: serde_json::Value =
            serde_json::from_slice(&legacy).map_err(|err| err.to_string())?;
        stored_value
            .as_object_mut()
            .ok_or("envelope must be object")?
            .insert(
                "payload_digest".to_owned(),
                serde_json::json!(envelope.expected_digest()?),
            );
        assert_eq!(
            stored_value, legacy_value,
            "all fields and digest stay equal"
        );
        for bytes in [&stored, &legacy] {
            std::fs::write(&entry, bytes).map_err(|err| err.to_string())?;
            match cache.load_file_facts(&key) {
                CacheLoad::Hit(loaded) => assert_eq!(loaded, facts),
                other => return Err(format!("old/new encoding failed admission: {other:?}")),
            }
            assert!(cache.known_file_paths().contains(file));
            let header = read_file_fact_header(&entry).ok_or("missing header")?;
            assert_eq!(header.file_path, file);
            assert_eq!(header.analyzer_version, key.analyzer_version);
        }
        // Corruption must still be rejected after reformatting. Do not
        // recompute the digest when changing a served fact.
        let mut corrupt = stored_value;
        corrupt["file_facts"]["source"] = serde_json::json!("tampered");
        std::fs::write(
            &entry,
            serde_json::to_vec(&corrupt).map_err(|err| err.to_string())?,
        )
        .map_err(|err| err.to_string())?;
        assert!(matches!(
            cache.load_file_facts(&key),
            CacheLoad::CorruptIgnored { .. }
        ));
        println!(
            "file-fact-storage {file:?}: source={} legacy={} stored={}",
            source.len(),
            legacy.len(),
            stored.len()
        );
        let mut timings = Vec::new();
        for compact in [false, true] {
            let start = std::time::Instant::now();
            for _ in 0..10 {
                let digest = envelope.expected_digest()?;
                let bytes = if compact {
                    encode_integrity_body_compact(&envelope, digest)?
                } else {
                    serde_json::to_vec_pretty(&checksummed_body(&envelope, digest))
                        .map_err(|err| err.to_string())?
                };
                std::hint::black_box(bytes);
            }
            timings.push(start.elapsed().as_micros());
        }
        println!(
            "file-fact-encode {file:?}: rounds=10 pretty_us={} compact_us={} (debug profile; includes digest; excludes parse/IO)",
            timings[0], timings[1]
        );
        stored_bytes += stored.len();
        legacy_bytes += legacy.len();
    }
    assert!(
        stored_bytes < legacy_bytes,
        "production store must remove formatting bytes: stored={stored_bytes}, legacy={legacy_bytes}"
    );
    Ok(())
}

#[test]
fn store_file_facts_writes_the_owned_envelope_bytes() -> Result<(), String> {
    use crate::analysis::syntax::{RaRustSyntaxAdapter, RustSyntaxAdapter};
    // The store path borrows the key and facts instead of cloning them
    // into an owned envelope; the entry on disk must stay byte-identical
    // to what the owned envelope encodes.
    let scratch = integrity_scratch("store-owned-bytes")?;
    let cache = RepoFileFactCache::at_dir(scratch.0.clone());
    let file = Path::new("src/lib.rs");
    let source = "pub fn f(x: u32) -> u32 { if x > 0 { x + 1 } else { 0 } }\n\
                      #[test] fn t() { assert_eq!(f(1), 2); }\n";
    let facts = RaRustSyntaxAdapter.summarize_file(file, source)?;
    let key = RepoFileFactCacheKey::new(file, source.as_bytes());
    cache.store_file_facts(&key, &facts)?;
    let owned = FileFactCacheEnvelope::new(key.clone(), facts);
    let on_disk = std::fs::read(cache.entry_path(&key)).map_err(|err| err.to_string())?;
    assert_eq!(on_disk, codec::encode_file_facts(&owned)?);
    Ok(())
}

/// Rewrites a stored entry's JSON body. `reframe` stamps a fresh digest
/// over the new body (a writer that produced this shape); otherwise the
/// original digest line stays in front of the edited body (tampering).
fn rewrite_file_fact_body(
    path: &Path,
    reframe: bool,
    edit: impl FnOnce(&mut serde_json::Value),
) -> Result<(), String> {
    let bytes = std::fs::read(path).map_err(|err| err.to_string())?;
    let sep = bytes
        .iter()
        .position(|byte| *byte == b'\n')
        .filter(|_| bytes.starts_with(b"sha256:"))
        .ok_or("stored entry must be framed behind a digest line")?;
    let mut envelope: serde_json::Value =
        serde_json::from_slice(&bytes[sep + 1..]).map_err(|err| err.to_string())?;
    edit(&mut envelope);
    let body = serde_json::to_vec(&envelope).map_err(|err| err.to_string())?;
    let out = if reframe {
        framed_file_fact_entry(&body)
    } else {
        let mut out = bytes[..=sep].to_vec();
        out.extend_from_slice(&body);
        out
    };
    std::fs::write(path, out).map_err(|err| err.to_string())
}

#[test]
fn file_fact_entry_with_unknown_probe_shape_kind_loads_corrupt_ignored() -> Result<(), String> {
    use crate::analysis::syntax::{RaRustSyntaxAdapter, RustSyntaxAdapter};
    // #5415 step 1: unknown kind strings fail at the decode boundary.
    // This pins the full cache-load path, not just enum deserialization:
    // the entry quarantines with a decode reason and a re-stored valid
    // entry serves the same key again.
    let scratch = integrity_scratch("unknown-probe-shape-kind")?;
    let cache = RepoFileFactCache::at_dir(scratch.0.clone());
    let file = Path::new("src/lib.rs");
    let source = "fn f(x: u32) -> u32 { if x > 0 { x } else { 0 } }\n";
    let facts = RaRustSyntaxAdapter.summarize_file(file, source)?;
    if facts.probe_shapes.is_empty() {
        return Err("predicate fixture must decode at least one probe shape".to_owned());
    }
    let key = RepoFileFactCacheKey::new(file, source.as_bytes());
    cache.store_file_facts(&key, &facts)?;
    if !matches!(cache.load_file_facts(&key), CacheLoad::Hit(_)) {
        return Err("seeded file facts must warm hit".to_owned());
    }
    let entry = cache.entry_path(&key);
    rewrite_file_fact_body(&entry, true, |envelope| {
        envelope["file_facts"]["probe_shapes"][0]["kind"] =
            serde_json::Value::String("future_shape".to_string());
    })?;
    match cache.load_file_facts(&key) {
        CacheLoad::CorruptIgnored { reason } if reason.contains("decode file facts") => {}
        other => {
            return Err(format!(
                "unknown probe-shape kind must quarantine at decode, got {other:?}"
            ));
        }
    }
    cache.store_file_facts(&key, &facts)?;
    if !matches!(cache.load_file_facts(&key), CacheLoad::Hit(_)) {
        return Err("re-stored valid facts must serve the quarantined key".to_owned());
    }
    Ok(())
}

#[test]
fn file_fact_entry_with_legacy_bare_string_body_loads_corrupt_ignored() -> Result<(), String> {
    use crate::analysis::syntax::{RaRustSyntaxAdapter, RustSyntaxAdapter};
    // #5415 step 2: a 1.20-shaped payload (bare-string bodies) placed at
    // a current entry path must quarantine at decode, never silently load.
    // This pins the full cache-load path, not just JSON-value rejection.
    let scratch = integrity_scratch("legacy-bare-string-body")?;
    let cache = RepoFileFactCache::at_dir(scratch.0.clone());
    let file = Path::new("src/lib.rs");
    let source = "fn f(x: u32) -> u32 { if x > 0 { x } else { 0 } }\n";
    let facts = RaRustSyntaxAdapter.summarize_file(file, source)?;
    if facts.functions.is_empty() {
        return Err("fixture must decode at least one function".to_owned());
    }
    let key = RepoFileFactCacheKey::new(file, source.as_bytes());
    cache.store_file_facts(&key, &facts)?;
    if !matches!(cache.load_file_facts(&key), CacheLoad::Hit(_)) {
        return Err("seeded file facts must warm hit".to_owned());
    }
    let entry = cache.entry_path(&key);
    rewrite_file_fact_body(&entry, true, |envelope| {
        envelope["file_facts"]["functions"][0]["body"] = serde_json::Value::String(
            "fn f(x: u32) -> u32 { if x > 0 { x } else { 0 } }".to_string(),
        );
    })?;
    match cache.load_file_facts(&key) {
        CacheLoad::CorruptIgnored { reason } if reason.contains("decode file facts") => {}
        other => {
            return Err(format!(
                "legacy bare-string body must quarantine at decode, got {other:?}"
            ));
        }
    }
    cache.store_file_facts(&key, &facts)?;
    if !matches!(cache.load_file_facts(&key), CacheLoad::Hit(_)) {
        return Err("re-stored valid facts must serve the quarantined key".to_owned());
    }
    Ok(())
}

#[test]
fn file_fact_entry_with_legacy_stored_file_calls_loads_derived() -> Result<(), String> {
    use crate::analysis::syntax::{RaRustSyntaxAdapter, RustSyntaxAdapter};
    // #5415 step 3: a 1.21-shaped payload (stored file-level `calls`)
    // placed at a 1.22 entry path must still load, with the stored copy
    // ignored: derivation from per-function calls is authoritative. The
    // legacy bytes below contradict the functions on purpose, so a load
    // that trusted them would surface the phantom call.
    let scratch = integrity_scratch("legacy-stored-file-calls")?;
    let cache = RepoFileFactCache::at_dir(scratch.0.clone());
    let file = Path::new("src/lib.rs");
    let source = "fn f(x: u32) -> u32 { helper(x) }\nfn helper(y: u32) -> u32 { y }\n";
    let facts = RaRustSyntaxAdapter.summarize_file(file, source)?;
    if facts.functions.iter().all(|f| f.calls.is_empty()) {
        return Err("fixture must produce per-function calls".to_owned());
    }
    let expected = facts.file_calls();
    if expected.is_empty() {
        return Err("fixture must derive file-level calls".to_owned());
    }
    let key = RepoFileFactCacheKey::new(file, source.as_bytes());
    cache.store_file_facts(&key, &facts)?;
    if !matches!(cache.load_file_facts(&key), CacheLoad::Hit(_)) {
        return Err("seeded file facts must warm hit".to_owned());
    }
    let entry = cache.entry_path(&key);
    rewrite_file_fact_body(&entry, true, |envelope| {
        envelope["file_facts"]["calls"] = serde_json::json!([{
            "line": 999,
            "name": "phantom",
            "text": "phantom()",
        }]);
    })?;
    match cache.load_file_facts(&key) {
        CacheLoad::Hit(loaded) if loaded.file_calls() == expected => {}
        other => {
            return Err(format!(
                "legacy stored calls must load derived from functions, got {other:?}"
            ));
        }
    }
    Ok(())
}

#[test]
fn empty_macro_call_predecessor_from_another_build_misses_and_current_reuses() -> Result<(), String>
{
    use crate::analysis::syntax::{RaRustSyntaxAdapter, RustSyntaxAdapter};
    let scratch = integrity_scratch("empty-macro-call-producer")?;
    let cache = RepoFileFactCache::at_dir(scratch.0.clone());
    let file = Path::new("src/lib.rs");
    let source =
        include_str!("../../../../../fixtures/predicate_empty_macro_boundary/input/src/lib.rs");
    let current = RaRustSyntaxAdapter.summarize_file(file, source)?;
    assert_eq!(current.tests.len(), 1);
    let owner_call = |facts: &FileFacts| {
        facts.tests[0]
            .calls
            .iter()
            .find(|call| call.name == "discounted_total")
            .map(|call| call.text.clone())
    };
    let current_call = owner_call(&current).ok_or("missing independent real call")?;
    assert!(current_call.contains("assert_eq!(discounted_total(90, 100), 90)"));
    assert!(!current_call.contains("discounted_total(100, 100)"));
    let (old_offset, old_line) = source
        .lines()
        .enumerate()
        .find(|(_, line)| line.contains("discard_tokens!(discounted_total"))
        .ok_or("missing mixed-line predecessor stimulus")?;
    let old_line = old_line.trim().to_string();
    // Explicit synthesized e290-shaped predecessor, not an execution of
    // an old parser. The separate retained CLI receipt owns that capture.
    let mut favorable = current.clone();
    let restore_old_text =
        |calls: &mut crate::analysis::facts::SharedFactSlice<crate::analysis::facts::CallFact>| {
            for call in calls
                .make_mut()
                .iter_mut()
                .filter(|call| call.name == "discounted_total" && call.line == old_offset + 1)
            {
                call.text = old_line.clone().into();
            }
        };
    for function in &mut favorable.functions {
        restore_old_text(&mut function.calls);
    }
    for test in &mut favorable.tests {
        restore_old_text(&mut test.calls);
    }
    let current_key = RepoFileFactCacheKey::new(file, source.as_bytes());
    let old_key = RepoFileFactCacheKey {
        analyzer_version: format!(
            "{}+e29014500f09e284f88d19bcd68b99aa1496d3a5",
            env!("CARGO_PKG_VERSION")
        ),
        ..current_key.clone()
    };
    assert_eq!(old_key.schema_version, current_key.schema_version);
    assert_ne!(old_key.analyzer_version, current_key.analyzer_version);
    cache.store_file_facts(&old_key, &favorable)?;
    assert!(
        matches!(cache.load_file_facts(&old_key), CacheLoad::Hit(ref facts) if owner_call(facts) == Some(old_line.clone().into()))
    );
    assert!(matches!(
        cache.load_file_facts(&current_key),
        CacheLoad::Miss
    ));
    cache.store_file_facts(&current_key, &current)?;
    assert!(
        matches!(cache.load_file_facts(&current_key), CacheLoad::Hit(ref facts) if facts == &current)
    );
    Ok(())
}

#[test]
fn discarded_property_oracle_predecessor_misses_and_current_facts_reuse() -> Result<(), String> {
    use crate::analysis::syntax::{RaRustSyntaxAdapter, RustSyntaxAdapter};
    let scratch = integrity_scratch("discarded-property-oracle")?;
    let cache = RepoFileFactCache::at_dir(scratch.0.clone());
    let file = Path::new("src/property.rs");
    let source = "fn owner(x: i32) -> i32 { x }\n#[test]\nfn boundary() {\n let _ = owner(1);\n proptest! { ensure!(owner(1) == 1, \"discarded\"); }\n}\n";
    let current = RaRustSyntaxAdapter.summarize_file(file, source)?;
    assert_eq!(current.tests.len(), 1);
    assert!(current.tests[0].assertions.is_empty());
    let ordinary = source.replace(
        "proptest! { ensure!(owner(1) == 1, \"discarded\"); }",
        "ensure!(owner(1) == 1, \"ordinary\");",
    );
    let ordinary = RaRustSyntaxAdapter.summarize_file(file, &ordinary)?;
    assert_eq!(ordinary.tests.len(), 1);
    assert!(!ordinary.tests[0].assertions.is_empty());
    // Synthesized favorable predecessor: retain identical original source,
    // functions/tests/calls, but import a real ordinary-oracle fact into
    // the discarded span. This is not a claimed execution of the old parser.
    let mut favorable = current.clone();
    favorable.tests[0].assertions = ordinary.tests[0].assertions.clone();
    let current_key = RepoFileFactCacheKey::new(file, source.as_bytes());
    let previous_key = RepoFileFactCacheKey {
        schema_version: "1.17".to_string(),
        ..current_key.clone()
    };
    cache.store_file_facts(&previous_key, &favorable)?;
    assert!(
        matches!(cache.load_file_facts(&previous_key), CacheLoad::Hit(ref facts) if !facts.tests[0].assertions.is_empty())
    );
    assert!(matches!(
        cache.load_file_facts(&current_key),
        CacheLoad::Miss
    ));
    cache.store_file_facts(&current_key, &current)?;
    assert!(
        matches!(cache.load_file_facts(&current_key), CacheLoad::Hit(ref facts) if facts == &current && facts.tests[0].assertions.is_empty())
    );
    Ok(())
}

#[test]
fn favorable_classified_predecessors_miss_and_current_values_reuse() -> Result<(), String> {
    for (semantic_predecessor, previous_full, previous_compact) in [
        ("historical", "1.27", "0.33"),
        ("historical", "1.32", "0.38"),
        ("historical", "1.33", "0.39"),
        ("historical", "1.34", "0.40"),
        ("historical", "1.35", "0.41"),
        ("historical", "1.36", "0.42"),
        ("historical", "1.37", "0.43"),
        ("historical", "1.38", "0.44"),
        ("historical", "1.71", "0.77"),
        ("historical", "1.72", "0.78"),
        ("historical", "1.73", "0.79"),
        // #7490: preserve the immediately preceding main generation.
        ("historical", "1.157", "0.159"),
        ("historical", "1.158", "0.160"),
        // Independent successors shared version numbers but not semantics.
        ("7490-boundary-pairing", "1.159", "0.161"),
        ("12010-sink-identity", "1.159", "0.161"),
        ("external-observer-interception", "1.160", "0.162"),
        ("pre-main-composition", "1.161", "0.163"),
        ("crate-alias-interception", "1.162", "0.164"),
        ("pre-field-snapshot-composition", "1.163", "0.165"),
        ("pre-returned-boundary-pairing", "1.164", "0.166"),
        ("pre-scalar-and-unit-error-identity", "1.165", "0.167"),
        ("pre-helper-and-formatted-effect-identity", "1.166", "0.168"),
        ("pre-tuple-component-identity", "1.167", "0.169"),
        ("pre-sealed-tuple-iterator-scope", "1.168", "0.170"),
        ("pre-complete-tuple-dispatch-context", "1.169", "0.171"),
        ("pre-exact-tuple-field-owner", "1.170", "0.172"),
        ("pre-main-glob-composition", "1.171", "0.173"),
        ("pre-guarded-error-limitation", "1.172", "0.174"),
        ("pre-guard-fn-token-lookup", "1.173", "0.175"),
        ("pre-borrowed-bool-pairing", "1.174", "0.176"),
        ("pre-selected-unit-error-row", "1.175", "0.177"),
        ("pre-bool-clone-dispatch", "1.176", "0.178"),
        ("pre-affirmative-observer-identity", "1.177", "0.179"),
        ("pre-composed-method-getter-identity", "1.178", "0.180"),
        ("pre-getter-default-dispatch-closure", "1.179", "0.181"),
        (
            "pre-closed-collection-and-qualified-observers",
            "1.180",
            "0.182",
        ),
        ("pre-typed-value-and-success-receipts", "1.181", "0.183"),
        (
            "pre-exact-observer-coordinates-and-scalars",
            "1.182",
            "0.184",
        ),
        ("pre-honest-transfer-and-dispatch-limits", "1.183", "0.185"),
        ("pre-per-occurrence-observer-pairing", "1.184", "0.186"),
        ("pre-typed-observer-preservation", "1.185", "0.187"),
        ("pre-observer-binding-closure", "1.186", "0.188"),
        ("pre-operator-drop-closure", "1.187", "0.189"),
        ("pre-current-swarm-and-retained-source", "1.195", "0.197"),
        ("pre-protected-rebound-and-deleted-guard", "1.196", "0.198"),
        ("pre-base-constructor-identity", "1.197", "0.199"),
        ("pre-unit-tail-statement-block", "1.201", "0.203"),
        ("pre-test-local-empty-macro", "1.200", "0.202"),
        ("pre-same-line-owner-inputs", "1.199", "0.201"),
        ("pre-selected-cargo-target", "1.198", "0.200"),
        // Protected main's last generation before this composition, and
        // the import line's own predecessor.
        ("protected-main-selected-cargo-target", "1.185", "0.187"),
        ("pre-protected-main-composition", "1.202", "0.204"),
        // Protected main's attribute-macro scope generation (#12857) and
        // the first composition it was merged into.
        ("protected-main-attribute-macro-scope", "1.187", "0.189"),
        ("protected-main-std-rooted-import", "1.189", "0.191"),
        ("pre-attribute-macro-scope-composition", "1.203", "0.205"),
        ("pre-std-rooted-import-composition", "1.204", "0.206"),
        // Both colliding 1.218/0.220 meanings must miss the joined 1.222.
        ("history-sync-composition", "1.218", "0.220"),
        ("receiver-kind-after-generics", "1.218", "0.220"),
        ("transparent-context-scan", "1.219", "0.221"),
        // Both 1.231/0.233 meanings must miss the joined 1.232.
        ("import-fresh-number", "1.231", "0.233"),
        ("bare-name-return-tail", "1.231", "0.233"),
    ] {
        for compact in [false, true] {
            for sharded in [false, true] {
                let scratch = integrity_scratch("property-classified-generation")?;
                let cache = RepoSeamFactCache::at_dir(scratch.0.clone());
                let mut current_key = empty_state().cache_key();
                if compact {
                    current_key.schema_version =
                        COMPACT_CLASSIFIED_SEAM_CACHE_SCHEMA_VERSION.to_string();
                }
                let previous_key = RepoSeamCacheKey {
                    schema_version: if compact {
                        previous_compact
                    } else {
                        previous_full
                    }
                    .to_string(),
                    ..current_key.clone()
                };
                // Representative synthesized favorable classification, not
                // a claimed capture from the old whole-analyzer execution.
                let mut favorable = synthesized_discarded_oracle_classified();
                favorable.evidence.discriminate.summary =
                    format!("Synthesized favorable {semantic_predecessor} predecessor");
                let count = if sharded { 2 } else { 1 };
                let store_limit = if sharded { 1 } else { 10 };
                let favorable = vec![favorable; count];
                cache.store_classified_seams_with_limit(
                    &previous_key,
                    &favorable,
                    None,
                    store_limit,
                )?;
                assert_classified_cache_values(&cache, &previous_key, &favorable)?;
                assert!(matches!(
                    cache.load_classified_seams_with_fallback(&current_key)?,
                    CacheLoad::Miss
                ));
                if sharded {
                    assert!(cache.sharded_manifest_path(&previous_key).exists());
                    assert!(!cache.entry_path(&previous_key).exists());
                } else {
                    let stale = std::fs::read(cache.entry_path(&previous_key))
                        .map_err(|error| error.to_string())?;
                    std::fs::write(cache.entry_path(&current_key), stale)
                        .map_err(|error| error.to_string())?;
                    assert!(matches!(
                        cache.load_classified_seams_with_fallback(&current_key)?,
                        CacheLoad::Miss
                    ));
                }
                let mut corrected = sample_classified();
                corrected.class = SeamGripClass::ReachableUnrevealed;
                corrected.evidence.observe.state = StageState::No;
                corrected.evidence.discriminate.state = StageState::No;
                let corrected = vec![corrected; count];
                cache.store_classified_seams_with_limit(
                    &current_key,
                    &corrected,
                    None,
                    store_limit,
                )?;
                assert_classified_cache_values(&cache, &current_key, &corrected)?;
            }
        }
    }
    Ok(())
}

#[test]
fn favorable_shard_predecessors_are_refused_with_current_outer_key() -> Result<(), String> {
    for previous in [
        "0.33", "0.38", "0.39", "0.40", "0.41", "0.42", "0.43", "0.44", "0.159", "0.160", "0.161",
        "0.162", "0.163", "0.164", "0.165", "0.166", "0.167", "0.168", "0.169", "0.170",
    ] {
        for compact in [false, true] {
            let scratch = integrity_scratch("property-shard-generation")?;
            let cache = RepoSeamFactCache::at_dir(scratch.0.clone());
            let mut key = empty_state().cache_key();
            if compact {
                key.schema_version = COMPACT_CLASSIFIED_SEAM_CACHE_SCHEMA_VERSION.to_string();
            }
            let favorable = synthesized_discarded_oracle_classified();
            let favorable = vec![favorable; 2];
            cache.store_classified_seams_with_limit(&key, &favorable, None, 1)?;
            assert_classified_cache_values(&cache, &key, &favorable)?;
            // Hold outer identity fixed to challenge the independent shard
            // generation, rather than only missing a differently keyed path.
            let path = cache.sharded_manifest_path(&key);
            let mut manifest = codec::decode_sharded_manifest(
                &std::fs::read(&path).map_err(|error| error.to_string())?,
            )?;
            manifest.sharded_cache_schema_version = previous.to_string();
            for shard in &manifest.shards {
                let path = cache.sharded_entry_dir(&key).join(&shard.file);
                let mut envelope =
                    codec::decode_shard(&std::fs::read(&path).map_err(|error| error.to_string())?)?;
                assert_eq!(envelope.classified_seams.len(), 1);
                assert_eq!(
                    envelope.classified_seams[0].class,
                    SeamGripClass::StronglyGripped
                );
                envelope.sharded_cache_schema_version = previous.to_string();
                std::fs::write(&path, codec::encode_shard(&envelope)?)
                    .map_err(|error| error.to_string())?;
                let seeded =
                    codec::decode_shard(&std::fs::read(path).map_err(|error| error.to_string())?)?;
                seeded.validate_integrity()?;
            }
            std::fs::write(&path, codec::encode_sharded_manifest(&manifest)?)
                .map_err(|error| error.to_string())?;
            let seeded = codec::decode_sharded_manifest(
                &std::fs::read(path).map_err(|error| error.to_string())?,
            )?;
            seeded.validate_integrity()?;
            assert!(matches!(
                cache.load_classified_seams_with_fallback(&key)?,
                CacheLoad::Miss
            ));
            let corrected = vec![sample_classified(); 2];
            cache.store_classified_seams_with_limit(&key, &corrected, None, 1)?;
            assert_classified_cache_values(&cache, &key, &corrected)?;
        }
    }
    Ok(())
}

fn assert_classified_cache_values(
    cache: &RepoSeamFactCache,
    key: &RepoSeamCacheKey,
    expected: &[ClassifiedSeam],
) -> Result<(), String> {
    let CacheLoad::Hit((actual, _, _)) = cache.load_classified_seams_with_fallback(key)? else {
        return Err("expected an actual nonempty classified warm hit".to_string());
    };
    assert!(!actual.is_empty());
    assert_eq!(
        serde_json::to_value(actual).map_err(|error| error.to_string())?,
        serde_json::to_value(expected).map_err(|error| error.to_string())?
    );
    Ok(())
}

fn synthesized_discarded_oracle_classified() -> ClassifiedSeam {
    let mut favorable = sample_classified();
    favorable.class = SeamGripClass::StronglyGripped;
    for stage in [
        &mut favorable.evidence.activate,
        &mut favorable.evidence.propagate,
        &mut favorable.evidence.observe,
        &mut favorable.evidence.discriminate,
    ] {
        stage.state = StageState::Yes;
        stage.confidence = Confidence::High;
        stage.summary = "Synthesized favorable discarded-oracle predecessor".to_string();
    }
    favorable
}

#[test]
fn file_fact_generation_before_diagnostic_operands_is_a_miss() -> Result<(), String> {
    use crate::analysis::syntax::{RaRustSyntaxAdapter, RustSyntaxAdapter};
    use crate::domain::OracleKind;

    let scratch = integrity_scratch("diagnostic-oracle-generation")?;
    let cache = RepoFileFactCache::at_dir(scratch.0.clone());
    let file = Path::new("src/diagnostic.rs");
    let source = r#"#[test] fn t() { assert_eq!(rdr.len(), 10, "Err(ReadError::Closed)"); }"#;
    let current_facts = RaRustSyntaxAdapter.summarize_file(file, source)?;
    assert_eq!(current_facts.tests.len(), 1);
    assert_eq!(current_facts.tests[0].assertions.len(), 1);
    assert_eq!(
        current_facts.tests[0].assertions[0].kind,
        OracleKind::ExactValue
    );
    let current_key = RepoFileFactCacheKey::new(file, source.as_bytes());
    let previous_key = RepoFileFactCacheKey {
        schema_version: "1.14".to_string(),
        ..current_key.clone()
    };
    let mut previous_facts = current_facts.clone();
    previous_facts.tests[0].assertions[0].kind = OracleKind::ExactErrorVariant;
    cache.store_file_facts(&previous_key, &previous_facts)?;
    assert!(matches!(
        cache.load_file_facts(&previous_key),
        CacheLoad::Hit(_)
    ));
    assert!(matches!(
        cache.load_file_facts(&current_key),
        CacheLoad::Miss
    ));
    cache.store_file_facts(&current_key, &current_facts)?;
    match cache.load_file_facts(&current_key) {
        CacheLoad::Hit(facts) => assert_eq!(facts, current_facts),
        other => {
            return Err(format!(
                "current diagnostic facts did not round trip: {other:?}"
            ));
        }
    }
    Ok(())
}

#[test]
fn inventory_reads_headers_and_validates_only_the_files_asked_about() -> Result<(), String> {
    let dir = isolated_dir("inventory-headers");
    ignore_remove_dir_all(&dir);
    let cache = RepoFileFactCache::at_dir(dir.clone());
    let files = ["src/a.rs", "src/b.rs", "src/c.rs"];
    for file in files {
        let key = RepoFileFactCacheKey::new(Path::new(file), file.as_bytes());
        cache.store_file_facts(&key, &FileFacts::default())?;
    }
    INTEGRITY_WORK.with(|work| work.set((0, 0, 0)));
    let known = cache.known_file_paths();
    let (snapshot_hashes, _, _) = INTEGRITY_WORK.with(std::cell::Cell::get);
    assert_eq!(snapshot_hashes, 0, "the snapshot must not hash any body");
    assert!(known.contains(Path::new("src/b.rs")));
    assert!(!known.contains(Path::new("src/missing.rs")));
    let (asked_hashes, _, _) = INTEGRITY_WORK.with(std::cell::Cell::get);
    assert_eq!(asked_hashes, 1, "only the asked file's entry is validated");
    assert_eq!(known.validated_paths().len(), files.len());
    ignore_remove_dir_all(&dir);
    Ok(())
}

#[test]
fn inventory_still_rejects_a_tampered_body_behind_a_valid_header() -> Result<(), String> {
    let dir = isolated_dir("inventory-tampered");
    ignore_remove_dir_all(&dir);
    let cache = RepoFileFactCache::at_dir(dir.clone());
    let file = Path::new("src/lib.rs");
    let key = RepoFileFactCacheKey::new(file, b"pub fn a() {}\n");
    cache.store_file_facts(&key, &FileFacts::default())?;
    let path = cache.entry_path(&key);
    rewrite_file_fact_body(&path, false, |entry| {
        entry["file_facts"]["used_lexical_fallback"] = serde_json::Value::Bool(true);
    })?;
    let known = cache.known_file_paths();
    // The snapshot keeps the tampered entry as a candidate: it judged
    // only the header. An inventory that decoded and validated every body
    // up front would already have dropped it here.
    assert!(
        known.candidates.contains_key(file),
        "the snapshot must not validate bodies"
    );
    assert!(
        !known.contains(file),
        "a header match alone must not count as a known file"
    );
    ignore_remove_dir_all(&dir);
    Ok(())
}

#[test]
fn header_prefix_matches_the_full_decode_and_falls_back_past_the_prefix() -> Result<(), String> {
    let dir = isolated_dir("inventory-prefix");
    ignore_remove_dir_all(&dir);
    let cache = RepoFileFactCache::at_dir(dir.clone());
    let key = RepoFileFactCacheKey::new(Path::new("src/x.rs"), b"x");
    cache.store_file_facts(&key, &FileFacts::default())?;
    let framed = std::fs::read(cache.entry_path(&key)).map_err(|err| err.to_string())?;
    // The entry is framed behind its digest line; the header sits at the
    // start of the body that follows.
    let bytes = split_framed_header(&framed).to_vec();
    assert!(
        bytes.len() < framed.len(),
        "a stored entry carries a digest header"
    );
    let full: FileFactCacheHeader =
        serde_json::from_slice(&bytes).map_err(|err| err.to_string())?;
    let from_disk =
        read_file_fact_header(&cache.entry_path(&key)).ok_or("framed header must read")?;
    assert_eq!(from_disk.file_path, full.file_path);
    // Any cut after the header fields still yields the same header.
    let cut = bytes.len().min(400);
    let prefixed = header_from_prefix(bytes.get(..cut).ok_or("short entry")?)
        .ok_or("header must parse from the entry's first bytes")?;
    assert_eq!(prefixed.file_path, full.file_path);
    assert_eq!(prefixed.analyzer_version, full.analyzer_version);
    assert_eq!(
        prefixed.file_fact_cache_schema_version,
        full.file_fact_cache_schema_version
    );
    // Header fields placed after a padding field longer than the prefix
    // are found by the whole-file fallback.
    // The bytes are spliced by hand: a `serde_json::Map` may sort its keys
    // and move the padding behind the header.
    let padded = dir.join("padded.json");
    let body = bytes
        .iter()
        .position(|byte| *byte == b'{')
        .and_then(|open| bytes.get(open + 1..))
        .ok_or("entry must be a JSON object")?;
    let mut spliced = format!(
        "{{\"padding\":\"{}\",",
        "p".repeat(2 * FILE_FACT_HEADER_PREFIX_BYTES as usize)
    )
    .into_bytes();
    spliced.extend_from_slice(body);
    std::fs::write(&padded, &spliced).map_err(|err| err.to_string())?;
    let prefix = spliced
        .get(..FILE_FACT_HEADER_PREFIX_BYTES as usize)
        .ok_or("padded entry must exceed the prefix")?;
    assert!(
        header_from_prefix(prefix).is_none(),
        "the prefix must not hold the header, so the fallback is exercised"
    );
    assert!(header_from_prefix(&[]).is_none());
    let fallback = read_file_fact_header(&padded).ok_or("fallback must find the header")?;
    assert_eq!(fallback.file_path, full.file_path);
    ignore_remove_dir_all(&dir);
    Ok(())
}

#[test]
fn file_fact_generation_before_the_guarded_grammar_fixes_is_a_miss() -> Result<(), String> {
    // #3731 review (warm caches hide guarded evidence): the guarded
    // grammar fixes change which oracle facts extraction emits
    // (bounded depth-0 terminal arms, first-comma `matches!` slices).
    // An envelope seeded under the pre-fix 1.2 generation must miss
    // the current generation's key with identical identity fields, so
    // a warm hit cannot replay conditional-failure matches and
    // message-sliced pins as live evidence.
    let dir = isolated_dir("gen-guarded-fix-facts");
    ignore_remove_dir_all(&dir);
    let cache = RepoFileFactCache::at_dir(dir.clone());
    let file = Path::new("src/guarded.rs");
    let content = "fn t() {
    match parse(input) {
        Ok(v) => {}
        Err(e) => panic!(\"{e}\")
    }
}
"
    .as_bytes()
    .to_vec();
    let previous_key = RepoFileFactCacheKey {
        schema_version: "1.2".to_string(),
        analyzer_version: crate::build_identity::cache_identity().to_string(),
        file_path: file.to_path_buf(),
        // Production derives this field via `hash_bytes`, so the seed
        // must too: the only difference from the current key is then
        // the schema generation, making the miss prove the boundary.
        content_hash: hash_bytes(&content),
    };
    cache.store_file_facts(&previous_key, &FileFacts::default())?;
    assert!(cache.entry_path(&previous_key).exists());

    // The current generation's key with identical identity must miss.
    let current_key = RepoFileFactCacheKey::new(file, &content);
    assert_ne!(previous_key.schema_version, current_key.schema_version);
    match cache.load_file_facts(&current_key) {
        CacheLoad::Miss => {}
        other => {
            return Err(format!(
                "expected Miss across the #3731 file-fact generation transition, got {other:?}"
            ));
        }
    }
    // Seed sanity: the previous key still reads its own envelope; it
    // is only reachable by a key current code never constructs.
    match cache.load_file_facts(&previous_key) {
        CacheLoad::Hit(_) => {}
        other => {
            return Err(format!(
                "seed sanity: previous key should read its own envelope, got {other:?}"
            ));
        }
    }
    ignore_remove_dir_all(&dir);
    Ok(())
}

#[test]
fn unavailable_cargo_identity_refuses_valid_full_and_compact_cache_payloads() -> Result<(), String>
{
    let mut key = empty_state().cache_key();
    key.workspace_manifests_hash.push(':');
    key.workspace_manifests_hash
        .push_str(CARGO_INPUT_IDENTITY_UNAVAILABLE);
    assert!(!key.is_reusable());
    match key.require_reusable() {
        Err(reason) => assert!(reason.contains(CARGO_INPUT_IDENTITY_UNAVAILABLE)),
        Ok(()) => return Err("unavailable key passed admission".to_string()),
    }
    for label in ["full-unavailable", "compact-unavailable"] {
        let dir = isolated_dir(label);
        let cache = RepoSeamFactCache::at_dir(dir.clone());
        std::fs::create_dir_all(&dir).map_err(|error| error.to_string())?;
        let envelope = CacheEnvelope::new(key.clone(), vec![sample_classified()], None);
        let bytes = codec::encode(&envelope)?;
        std::fs::write(cache.entry_path(&key), bytes).map_err(|error| error.to_string())?;
        // This is a valid checksummed same-key payload, so a miss must
        // come from admission, not missing or malformed cache bytes.
        assert!(matches!(
            cache.load_single_classified_seams(&key)?,
            CacheLoad::Hit(_)
        ));
        assert!(matches!(
            cache.load_classified_seams_with_fallback(&key)?,
            CacheLoad::Miss
        ));
        for result in [
            cache.store_classified_seams_with_limit(&key, &[sample_classified()], None, 10),
            cache.store_compact_classified_seams_with_limit(&key, &[sample_classified()], 10),
        ] {
            match result {
                Err(reason) => assert!(reason.contains(CARGO_INPUT_IDENTITY_UNAVAILABLE)),
                Ok(_) => {
                    return Err("unavailable key published classified evidence".to_string());
                }
            }
        }
        std::fs::remove_dir_all(dir).map_err(|error| error.to_string())?;
    }
    Ok(())
}

pub(super) fn sample_classified() -> ClassifiedSeam {
    let seam = RepoSeam::new(
        PathBuf::from("src/foo.rs"),
        "src/foo.rs::foo",
        SeamKind::PredicateBoundary,
        42,
        10,
        "x > 5".to_string(),
        RequiredDiscriminator::BoundaryValue {
            description: "x > 5".to_string(),
        },
        ExpectedSink::ReturnValue,
    );
    let evidence = TestGripEvidence {
        seam_id: seam.id().clone(),
        related_tests: Vec::new(),
        reach: StageEvidence::new(StageState::Yes, Confidence::High, "reach"),
        unresolved_reach_limit: None,
        activate: StageEvidence::new(StageState::Unknown, Confidence::Medium, "activate"),
        propagate: StageEvidence::new(StageState::Unknown, Confidence::Medium, "propagate"),
        observe: StageEvidence::new(StageState::Weak, Confidence::Low, "observe"),
        discriminate: StageEvidence::new(StageState::No, Confidence::Low, "discriminate"),
        observed_values: Vec::new(),
        missing_discriminators: Vec::new(),
        statically_contradicted_related_tests: 0,
        new_test_target: None,
        repair_target_spelled_function_names: BTreeMap::new(),
    };
    ClassifiedSeam {
        seam,
        evidence,
        class: SeamGripClass::Ungripped,
    }
}

fn integrity_scratch(label: &str) -> Result<IntegrityScratch, String> {
    let stamp = crate::testing::unique_temp_suffix();
    let path = std::env::temp_dir().join(format!("ripr-integrity-{label}-{stamp}"));
    std::fs::create_dir(&path).map_err(|err| err.to_string())?;
    Ok(IntegrityScratch(path))
}

struct IntegrityScratch(PathBuf);
impl Drop for IntegrityScratch {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn edit_integrity_payload(path: &Path, field: &str) -> Result<(), String> {
    let bytes = std::fs::read(path).map_err(|err| err.to_string())?;
    let original: serde_json::Value =
        serde_json::from_slice(&bytes).map_err(|err| err.to_string())?;
    let mut edited = original.clone();
    let target = edited
        .get_mut(field)
        .ok_or_else(|| format!("missing {field}"))?;
    *target = match field {
        "classified_seams" => {
            let first = target
                .get_mut("seams")
                .and_then(serde_json::Value::as_array_mut)
                .and_then(|seams| seams.first_mut())
                .ok_or("must edit actual nonempty seam evidence")?;
            let summary = first
                .get_mut("evidence")
                .and_then(|evidence| evidence.get_mut("reach"))
                .and_then(|reach| reach.get_mut("summary"))
                .ok_or("missing actual reach summary")?;
            let before = summary
                .as_str()
                .ok_or("reach summary must be string")?
                .to_owned();
            if before.is_empty() {
                return Err("observed reach summary must be nonempty".to_owned());
            }
            *summary = serde_json::Value::String("!".repeat(before.len()));
            target.clone()
        }
        "seam_limit_info" => serde_json::Value::Null,
        "lexical_fallback_files" => serde_json::json!(["src/forged.rs"]),
        _ => return Err("unsupported integrity stimulus".to_owned()),
    };
    if edited == original {
        return Err("stimulus must change semantic payload".to_owned());
    }
    for (key, value) in original.as_object().ok_or("envelope must be object")? {
        if key != field && edited.get(key) != Some(value) {
            return Err("stimulus changed identity, digest, or unrelated payload".to_owned());
        }
    }
    std::fs::write(
        path,
        serde_json::to_vec(&edited).map_err(|err| err.to_string())?,
    )
    .map_err(|err| err.to_string())
}

#[test]
fn full_and_sharded_envelopes_store_repeated_related_tests_once() -> Result<(), String> {
    use super::related_test_table::tests::{related, seam};
    use crate::domain::RelationReason;
    let a = related("a", RelationReason::SameModule);
    let b = related("b", RelationReason::SameModule);
    let seams = vec![
        seam(1, vec![a.clone(), b.clone()]),
        seam(2, vec![b, a.clone()]),
        seam(3, vec![a]),
    ];
    let expected = serde_json::to_value(&seams).map_err(|err| err.to_string())?;
    // Limit 10 keeps one full envelope; limit 1 shards one seam per file.
    for (label, limit) in [("full", 10), ("sharded", 1)] {
        let scratch = integrity_scratch(label)?;
        let cache = RepoSeamFactCache::at_dir(scratch.0.clone());
        let key = empty_state().cache_key();
        cache.store_classified_seams_with_limit(&key, &seams, None, limit)?;
        let mut tables = Vec::new();
        if limit >= seams.len() {
            tables.push(cache.entry_path(&key));
        } else {
            // Follow the manifest so the check holds for any shard file layout.
            let manifest = codec::decode_sharded_manifest(
                &std::fs::read(cache.sharded_manifest_path(&key))
                    .map_err(|err| format!("{label} manifest: {err}"))?,
            )?;
            for shard in &manifest.shards {
                tables.push(cache.sharded_entry_dir(&key).join(&shard.file));
            }
            assert_eq!(tables.len(), seams.len());
        }
        let mut stored_tests = 0;
        for path in &tables {
            let body: serde_json::Value = serde_json::from_slice(
                &std::fs::read(path).map_err(|err| format!("{label} {path:?}: {err}"))?,
            )
            .map_err(|err| err.to_string())?;
            stored_tests += body["classified_seams"]["related_tests"]
                .as_array()
                .ok_or_else(|| format!("{label}: missing related test table"))?
                .len();
        }
        // Full: one table of 2 distinct tests; sharded: each shard holds its own.
        assert_eq!(stored_tests, if limit >= seams.len() { 2 } else { 5 });
        let CacheLoad::Hit((loaded, _, _)) = cache.load_classified_seams_with_fallback(&key)?
        else {
            return Err(format!("{label}: stored seams must load"));
        };
        assert_eq!(
            serde_json::to_value(&loaded).map_err(|err| err.to_string())?,
            expected,
            "{label}"
        );
        // One shared record per distinct test, across shard files too.
        let tests = |seam: usize| &loaded[seam].evidence.related_tests;
        assert!(Arc::ptr_eq(&tests(0)[0], &tests(1)[1]), "{label}: a");
        assert!(Arc::ptr_eq(&tests(0)[0], &tests(2)[0]), "{label}: a");
        assert!(Arc::ptr_eq(&tests(0)[1], &tests(1)[0]), "{label}: b");
    }
    Ok(())
}

#[test]
fn classified_reference_budget_rejects_single_and_late_shard_without_a_prefix() -> Result<(), String>
{
    use super::related_test_table::tests::{related, seam};
    use crate::domain::RelationReason;

    let test = related("budget", RelationReason::SameModule);
    let seams = vec![
        seam(1, vec![test.clone(), test.clone()]),
        seam(2, vec![test]),
    ];
    for compact in [false, true] {
        for sharded in [false, true] {
            let scratch = integrity_scratch("reference-budget")?;
            let cache = RepoSeamFactCache::at_dir(scratch.0.clone());
            let mut key = empty_state().cache_key();
            if compact {
                key.schema_version = COMPACT_CLASSIFIED_SEAM_CACHE_SCHEMA_VERSION.to_owned();
            }
            cache.store_classified_seams_with_limit(
                &key,
                &seams,
                None,
                if sharded { 1 } else { 10 },
            )?;
            let load = || {
                related_test_table::with_test_classified_reference_limit(3, || {
                    cache.load_classified_seams_with_fallback(&key)
                })
            };
            assert!(matches!(load()?, CacheLoad::Hit((ref loaded, _, _)) if loaded.len() == 2));
            related_test_table::take_test_reference_clones();
            let path = if sharded {
                let manifest = codec::decode_sharded_manifest(
                    &std::fs::read(cache.sharded_manifest_path(&key))
                        .map_err(|err| err.to_string())?,
                )?;
                assert_eq!(manifest.shards.len(), 2);
                // The manifest names a shard as `g<id>/shard-N.json`. Resolve it
                // through the loader's own resolver so the path below is spelled
                // the way the load-side reason spells it: on Windows a plain
                // `join` keeps the `/` and the reason would not contain it (#13897).
                cache.sharded_shard_path(&key, 1)?
            } else {
                cache.entry_path(&key)
            };
            let mut body: serde_json::Value =
                serde_json::from_slice(&std::fs::read(&path).map_err(|err| err.to_string())?)
                    .map_err(|err| err.to_string())?;
            let seam_index = if sharded { 0 } else { 1 };
            body["classified_seams"]["seams"][seam_index]["evidence"]["related_tests"] = if sharded
            {
                serde_json::json!([0, 0, 0, 0])
            } else {
                serde_json::json!([0, 0])
            };
            std::fs::write(
                &path,
                serde_json::to_vec(&body).map_err(|err| err.to_string())?,
            )
            .map_err(|err| err.to_string())?;
            match load()? {
                CacheLoad::CorruptIgnored { reason } => {
                    assert!(reason.contains("related-test reference limit"), "{reason}");
                    assert!(reason.contains(&path.display().to_string()), "{reason}");
                }
                other => {
                    return Err(format!("over-limit generation must be rejected: {other:?}"));
                }
            }
            assert_eq!(
                related_test_table::take_test_reference_clones(),
                if sharded { 2 } else { 0 },
                "only the earlier valid shard may expand references"
            );
        }
    }
    Ok(())
}

#[test]
fn classified_reference_budget_refuses_default_scale_amplification() -> Result<(), String> {
    use super::related_test_table::tests::{related, seam};
    use crate::domain::RelationReason;

    let scratch = integrity_scratch("reference-budget-scale")?;
    let cache = RepoSeamFactCache::at_dir(scratch.0.clone());
    let key = empty_state().cache_key();
    let seams = [seam(1, vec![related("scale", RelationReason::SameModule)])];
    cache.store_classified_seams_with_limit(&key, &seams, None, 10)?;
    let path = cache.entry_path(&key);
    let mut body: serde_json::Value =
        serde_json::from_slice(&std::fs::read(&path).map_err(|err| err.to_string())?)
            .map_err(|err| err.to_string())?;
    let slot_bytes = std::mem::size_of::<Arc<RelatedTestGrip>>();
    let limit = CLASSIFIED_SEAM_CACHE_ENCODED_SHARD_CEILING_BYTES / slot_bytes.max(8);
    body["classified_seams"]["seams"][0]["evidence"]["related_tests"] =
        serde_json::Value::Array(vec![serde_json::json!(0); limit + 1]);
    let encoded = serde_json::to_vec(&body).map_err(|err| err.to_string())?;
    assert!(encoded.len() < CLASSIFIED_SEAM_CACHE_ENCODED_SHARD_CEILING_BYTES);
    related_test_table::take_test_reference_clones();
    let result =
        related_test_table::with_test_classified_reference_limit(limit, || codec::decode(&encoded));
    assert!(matches!(result, Err(ref reason) if reason.contains("related-test reference limit")));
    assert_eq!(related_test_table::take_test_reference_clones(), 0);
    println!(
        "reference-budget: encoded={} references={} limit={} requested-slot-bytes={}",
        encoded.len(),
        limit + 1,
        limit,
        (limit + 1) * slot_bytes
    );
    Ok(())
}

#[test]
fn same_key_classified_payload_and_metadata_edits_are_corrupt() -> Result<(), String> {
    for compact in [false, true] {
        let scratch = integrity_scratch(if compact { "compact" } else { "full" })?;
        let cache = RepoSeamFactCache::at_dir(scratch.0.clone());
        let mut key = empty_state().cache_key();
        if compact {
            key.schema_version = COMPACT_CLASSIFIED_SEAM_CACHE_SCHEMA_VERSION.to_owned();
        }
        let seams = vec![sample_classified()];
        let limit = CachedSeamLimitInfo {
            analyzed: 1,
            total: 2,
            source: SeamLimitSource::Configured,
        };
        for field in [
            "classified_seams",
            "seam_limit_info",
            "lexical_fallback_files",
        ] {
            if compact {
                cache.store_compact_classified_seams_with_limit_and_fallback(
                    &key,
                    &seams,
                    &[PathBuf::from("src/foo.rs")],
                    10,
                )?;
                // Compact has no capped-run input; the full owner covers that field.
                if field == "seam_limit_info" {
                    continue;
                }
            } else {
                cache.store_classified_seams_with_limit_and_fallback(
                    &key,
                    &seams,
                    Some(&limit),
                    &[PathBuf::from("src/foo.rs")],
                    10,
                )?;
            }
            if !matches!(cache.load_classified_seams_with_fallback(&key)?, CacheLoad::Hit((ref loaded, _, _)) if loaded.len() == 1)
            {
                return Err("actual seeded classified entry must warm hit".to_owned());
            }
            edit_integrity_payload(&cache.entry_path(&key), field)?;
            if !matches!(
                cache.load_classified_seams_with_fallback(&key)?,
                CacheLoad::CorruptIgnored { .. }
            ) {
                return Err(format!(
                    "{field} edit must reject matching-key entry (compact={compact})"
                ));
            }
        }
    }
    Ok(())
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(super) struct ClassifiedLoadWork {
    pub(super) reads_finished: usize,
    pub(super) decodes_started: usize,
    pub(super) decodes_finished: usize,
    pub(super) validations_started: usize,
}

thread_local! {
    static CLASSIFIED_LOAD_WORK: std::cell::Cell<ClassifiedLoadWork> =
        std::cell::Cell::new(ClassifiedLoadWork::default());
}

pub(super) fn record_classified_load(update: impl FnOnce(&mut ClassifiedLoadWork)) {
    CLASSIFIED_LOAD_WORK.with(|slot| {
        let mut work = slot.get();
        update(&mut work);
        slot.set(work);
    });
}

fn classified_load_work() -> ClassifiedLoadWork {
    CLASSIFIED_LOAD_WORK.with(std::cell::Cell::get)
}

fn classified_load_deadline_when(
    expired: impl Fn() -> bool + Send + Sync + 'static,
) -> cancellation::AnalysisCancellationToken {
    let now = std::time::Instant::now();
    let budget = std::time::Duration::from_secs(1);
    cancellation::AnalysisCancellationToken::with_budget(
        now,
        budget,
        Arc::new(move || if expired() { now + budget } else { now }),
    )
}

#[test]
fn classified_cache_cancellation_precedes_bad_digest() -> Result<(), String> {
    use cancellation::{AnalysisAbortKind, AnalysisCancellationToken, with_token};

    let mut failures = Vec::new();
    for (unit, stop_after) in [("single", 1), ("manifest", 1), ("last shard", 3)] {
        let scratch = integrity_scratch("classified-cancel-corrupt")?;
        let cache = RepoSeamFactCache::at_dir(scratch.0.clone());
        let key = empty_state().cache_key();
        let seams = vec![sample_classified(); 2];
        cache.store_classified_seams_with_limit(&key, &seams, None, 1)?;
        let path = match unit {
            "single" => {
                // Keep a valid sharded fallback under the same key.
                cache.store_classified_seams_with_limit(&key, &seams, None, 2)?;
                assert!(matches!(
                    cache.load_sharded_classified_seams(&key)?,
                    CacheLoad::Hit((ref loaded, _, _)) if loaded.len() == seams.len()
                ));
                cache.entry_path(&key)
            }
            "manifest" => cache.sharded_manifest_path(&key),
            _ => cache.sharded_shard_path(&key, 1)?,
        };
        assert_classified_cache_values(&cache, &key, &seams)?;
        write_invalid_integrity(&path, Some("sha256:bad"))?;

        let active = AnalysisCancellationToken::new();
        INTEGRITY_WORK.with(|work| work.set((0, 0, 0)));
        let result = with_token(&active, || cache.load_classified_seams_with_fallback(&key))?;
        assert!(
            matches!(result, CacheLoad::CorruptIgnored { ref reason }
                if reason.contains(&*path.to_string_lossy())
                    && reason.contains("mismatching semantic payload digest")),
            "{unit} should report corruption at {}: {result:?}",
            path.display()
        );
        assert_eq!(INTEGRITY_WORK.with(std::cell::Cell::get).0, stop_after);
        assert_eq!(active.observed_abort(), None);

        INTEGRITY_WORK.with(|work| work.set((0, 0, 0)));
        let token = classified_load_deadline_when(move || {
            INTEGRITY_WORK.with(std::cell::Cell::get).0 >= stop_after
        });
        let result = with_token(&token, || cache.load_classified_seams_with_fallback(&key));
        let hashes = INTEGRITY_WORK.with(std::cell::Cell::get).0;
        if result.as_ref().err().map(String::as_str) != Some("analysis cancelled: DeadlineExceeded")
            || token.observed_abort() != Some(AnalysisAbortKind::DeadlineExceeded)
            || hashes != stop_after
        {
            failures.push(format!(
                "{unit}: result {result:?}, hashes {hashes}/{stop_after}"
            ));
        }
    }
    assert!(failures.is_empty(), "{}", failures.join("\n"));
    Ok(())
}

#[test]
fn classified_cache_cancellation_stops_before_the_next_load_phase() -> Result<(), String> {
    use cancellation::{AnalysisAbortKind, with_token};

    let mut failures = Vec::new();
    // A sharded lookup first reads a missing single entry. Reaching the
    // last shard then requires a verified manifest and first shard.
    for (unit, reads, prior_units) in [("single", 1, 0), ("manifest", 2, 0), ("last shard", 4, 2)] {
        let scratch = integrity_scratch("classified-cancel-phase")?;
        let cache = RepoSeamFactCache::at_dir(scratch.0.clone());
        let key = empty_state().cache_key();
        let seams = vec![sample_classified(); 2];
        let store_limit = if unit == "single" { 2 } else { 1 };
        cache.store_classified_seams_with_limit(&key, &seams, None, store_limit)?;
        assert_classified_cache_values(&cache, &key, &seams)?;

        for after_decode in [false, true] {
            CLASSIFIED_LOAD_WORK.with(|slot| slot.set(ClassifiedLoadWork::default()));
            let decodes = prior_units + usize::from(after_decode);
            let token = classified_load_deadline_when(move || {
                let work = classified_load_work();
                if after_decode {
                    work.decodes_finished >= decodes
                } else {
                    work.reads_finished >= reads
                }
            });
            let result = with_token(&token, || cache.load_classified_seams_with_fallback(&key));
            let actual = classified_load_work();
            let expected = ClassifiedLoadWork {
                reads_finished: reads,
                decodes_started: decodes,
                decodes_finished: decodes,
                validations_started: prior_units,
            };
            if result.as_ref().err().map(String::as_str)
                != Some("analysis cancelled: DeadlineExceeded")
                || token.observed_abort() != Some(AnalysisAbortKind::DeadlineExceeded)
                || actual != expected
            {
                let phase = if after_decode { "decode" } else { "read" };
                failures.push(format!(
                    "{unit} after {phase}: result {result:?}, saw {actual:?}, expected {expected:?}"
                ));
            }
        }
    }
    assert!(failures.is_empty(), "{}", failures.join("\n"));
    Ok(())
}

#[test]
fn classified_cache_cancellation_discards_verified_prefixes() -> Result<(), String> {
    use crate::analysis::cancellation::{AnalysisAbortKind, AnalysisCancellationToken, with_token};
    use std::time::{Duration, Instant};

    for compact in [false, true] {
        for sharded in [false, true] {
            let scratch = integrity_scratch("classified-load-cancellation")?;
            let cache = RepoSeamFactCache::at_dir(scratch.0.clone());
            let mut key = empty_state().cache_key();
            let limit_info = (!compact).then_some(CachedSeamLimitInfo {
                analyzed: 3,
                total: 4,
                source: SeamLimitSource::Configured,
            });
            let mut seams = vec![sample_classified(); 3];
            seams[1].class = SeamGripClass::WeaklyGripped;
            seams[2].class = SeamGripClass::StronglyGripped;
            let fallback = vec![PathBuf::from("src/foo.rs")];
            let store_limit = if sharded { 1 } else { seams.len() };
            if compact {
                key.schema_version = COMPACT_CLASSIFIED_SEAM_CACHE_SCHEMA_VERSION.to_owned();
                cache.store_compact_classified_seams_with_limit_and_fallback(
                    &key,
                    &seams,
                    &fallback,
                    store_limit,
                )?;
            } else {
                cache.store_classified_seams_with_limit_and_fallback(
                    &key,
                    &seams,
                    limit_info.as_ref(),
                    &fallback,
                    store_limit,
                )?;
            }
            assert_eq!(cache.entry_path(&key).is_file(), !sharded);
            assert_eq!(cache.sharded_manifest_path(&key).is_file(), sharded);
            // Establish the hit and memoize the Git trust check before
            // applying the synthetic clock to classified loading.
            assert_classified_cache_values(&cache, &key, &seams)?;

            // The real digest counter distinguishes stopping at a verified
            // prefix from decoding every shard and refusing only at return.
            let total_hashes = if sharded { 4 } else { 1 };
            for stop_after in 0..=total_hashes {
                INTEGRITY_WORK.with(|work| work.set((0, 0, 0)));
                let now = Instant::now();
                let budget = Duration::from_secs(1);
                let token = AnalysisCancellationToken::with_budget(
                    now,
                    budget,
                    Arc::new(move || {
                        if INTEGRITY_WORK.with(std::cell::Cell::get).0 >= stop_after {
                            now + budget
                        } else {
                            now
                        }
                    }),
                );
                let result = with_token(&token, || cache.load_classified_seams_with_fallback(&key));
                assert_eq!(
                    result.as_ref().err().map(String::as_str),
                    Some("analysis cancelled: DeadlineExceeded"),
                    "compact={compact}, sharded={sharded}, stop_after={stop_after}: {result:?}"
                );
                assert_eq!(
                    token.observed_abort(),
                    Some(AnalysisAbortKind::DeadlineExceeded),
                    "compact={compact}, sharded={sharded}, stop_after={stop_after}: {result:?}"
                );
                assert_eq!(INTEGRITY_WORK.with(std::cell::Cell::get).0, stop_after);
            }

            let active = AnalysisCancellationToken::new();
            let CacheLoad::Hit((loaded, cached_limit, cached_fallback)) =
                with_token(&active, || cache.load_classified_seams_with_fallback(&key))?
            else {
                return Err(
                    "valid classified cache fixture must warm hit after cancellation".to_owned(),
                );
            };
            let to_json = |value: &[ClassifiedSeam]| {
                serde_json::to_value(value).map_err(|error| error.to_string())
            };
            assert_eq!(to_json(&loaded)?, to_json(&seams)?);
            assert_eq!(
                cached_limit.map(|limit| (limit.analyzed, limit.total, limit.source)),
                limit_info.map(|limit| (limit.analyzed, limit.total, limit.source))
            );
            assert_eq!(cached_fallback, fallback);
        }
    }
    Ok(())
}

#[test]
fn classified_integrity_rejects_whole_shard_set_and_never_hides_corrupt_single()
-> Result<(), String> {
    let scratch = integrity_scratch("fallback")?;
    let cache = RepoSeamFactCache::at_dir(scratch.0.clone());
    let key = empty_state().cache_key();
    let seams = vec![sample_classified(); 2];
    cache.store_classified_seams_with_limit(&key, &seams, None, 1)?;
    if cache.entry_path(&key).exists() {
        return Err("sharded seed must lack single entry".to_owned());
    }
    if !matches!(cache.load_classified_seams_with_fallback(&key)?, CacheLoad::Hit((ref loaded, _, _)) if loaded.len() == 2)
    {
        return Err("missing single must use complete valid shards".to_owned());
    }
    let manifest = cache.sharded_manifest_path(&key);
    let original_manifest = std::fs::read(&manifest).map_err(|err| err.to_string())?;
    edit_integrity_payload(&manifest, "lexical_fallback_files")?;
    if !matches!(
        cache.load_classified_seams_with_fallback(&key)?,
        CacheLoad::CorruptIgnored { .. }
    ) {
        return Err("edited manifest provenance must reject complete shard set".to_owned());
    }
    std::fs::write(&manifest, original_manifest).map_err(|err| err.to_string())?;
    let shard = cache.sharded_shard_path(&key, 0)?;
    let original = std::fs::read(&shard).map_err(|err| err.to_string())?;
    edit_integrity_payload(&shard, "classified_seams")?;
    if !matches!(
        cache.load_classified_seams_with_fallback(&key)?,
        CacheLoad::CorruptIgnored { .. }
    ) {
        return Err("one semantically edited shard must reject entire set".to_owned());
    }
    std::fs::write(&shard, original).map_err(|err| err.to_string())?;
    cache.store_classified_seams_with_limit(&key, &seams, None, 10)?;
    if !matches!(cache.load_sharded_classified_seams(&key)?, CacheLoad::Hit((ref loaded, _, _)) if loaded.len() == 2)
    {
        return Err(
            "alternative shards must still be valid before corrupt-single control".to_owned(),
        );
    }
    edit_integrity_payload(&cache.entry_path(&key), "classified_seams")?;
    if !matches!(
        cache.load_classified_seams_with_fallback(&key)?,
        CacheLoad::CorruptIgnored { .. }
    ) {
        return Err("corrupt single must not hide behind valid sharded fallback".to_owned());
    }
    Ok(())
}

#[test]
fn digest_valid_manifest_declaring_total_beyond_shard_list_degrades_before_allocation()
-> Result<(), String> {
    let scratch = integrity_scratch("total-seams")?;
    let cache = RepoSeamFactCache::at_dir(scratch.0.clone());
    let key = empty_state().cache_key();
    let seams = vec![sample_classified(); 2];
    for stimulus in ["declared_total", "per_shard_count"] {
        cache.store_classified_seams_with_limit(&key, &seams, None, 1)?;
        if !matches!(
            cache.load_sharded_classified_seams(&key)?,
            CacheLoad::Hit((ref loaded, _, _)) if loaded.len() == 2
        ) {
            return Err("actual seeded shard set must warm hit before minting".to_owned());
        }
        // Mint an internally valid manifest: rebind the semantic digest
        // over the mutated body exactly as the codec would for a (buggy)
        // writer. Integrity is not writer authentication, so the digest
        // cannot be the control that bounds the declared total — the
        // digest-bound shard list is. Without the pre-allocation
        // cross-check, `usize::MAX` reaches `Vec::with_capacity` and
        // aborts the analysis with a capacity overflow (#4382).
        let manifest_path = cache.sharded_manifest_path(&key);
        let bytes = std::fs::read(&manifest_path).map_err(|err| err.to_string())?;
        let mut manifest = codec::decode_sharded_manifest(&bytes)?;
        match stimulus {
            "declared_total" => manifest.total_seams = usize::MAX,
            "per_shard_count" => {
                if manifest.shards.is_empty() {
                    return Err("sharded seed must list at least one shard".to_owned());
                }
                manifest.shards[0].seams = usize::MAX;
            }
            other => return Err(format!("unsupported stimulus {other}")),
        }
        std::fs::write(&manifest_path, codec::encode_sharded_manifest(&manifest)?)
            .map_err(|err| err.to_string())?;
        if !matches!(
            cache.load_sharded_classified_seams(&key)?,
            CacheLoad::CorruptIgnored { .. }
        ) {
            return Err(format!(
                "{stimulus} beyond the shard list must degrade to a named rebuild, not abort"
            ));
        }
    }
    Ok(())
}

#[test]
fn integrity_policy_checks_current_digest_after_decoded_identity_and_excludes_invalid_inventory()
-> Result<(), String> {
    let scratch = integrity_scratch("policy")?;
    let file_cache = RepoFileFactCache::at_dir(scratch.0.join("file"));
    let key = RepoFileFactCacheKey::new(Path::new("src/lib.rs"), b"pub fn value() {}\n");
    let facts = FileFacts {
        path: PathBuf::from("src/lib.rs"),
        source: "pub fn value() {}\n".into(),
        ..FileFacts::default()
    };
    file_cache
        .store_file_facts(&key, &facts)
        .map_err(|err| err.to_string())?;
    let entry = file_cache.entry_path(&key);
    let original = std::fs::read(&entry).map_err(|err| err.to_string())?;
    for digest in [None, Some(serde_json::json!("sha256:invalid"))] {
        let mut value: serde_json::Value = serde_json::from_slice(split_framed_header(&original))
            .map_err(|err| err.to_string())?;
        let object = value.as_object_mut().ok_or("envelope must be object")?;
        object.remove("payload_digest");
        if let Some(digest) = digest {
            object.insert("payload_digest".to_owned(), digest);
        }
        std::fs::write(
            &entry,
            serde_json::to_vec(&value).map_err(|err| err.to_string())?,
        )
        .map_err(|err| err.to_string())?;
        if !matches!(
            file_cache.load_file_facts(&key),
            CacheLoad::CorruptIgnored { .. }
        ) || !file_cache.known_file_paths().validated_paths().is_empty()
        {
            return Err("current invalid digest must reject evidence and inventory".to_owned());
        }
        let object = value.as_object_mut().ok_or("envelope must be object")?;
        object.insert(
            "file_fact_cache_schema_version".to_owned(),
            serde_json::json!("1.9"),
        );
        std::fs::write(
            &entry,
            serde_json::to_vec(&value).map_err(|err| err.to_string())?,
        )
        .map_err(|err| err.to_string())?;
        if !matches!(file_cache.load_file_facts(&key), CacheLoad::Miss)
            || !file_cache.known_file_paths().validated_paths().is_empty()
        {
            return Err(
                "old decoded generation must invalidate before missing/bad digest".to_owned(),
            );
        }
    }
    file_cache
        .store_file_facts(&key, &facts)
        .map_err(|err| err.to_string())?;
    if !file_cache
        .known_file_paths()
        .contains(Path::new("src/lib.rs"))
    {
        return Err("valid entry must remain inventory".to_owned());
    }
    let mut signed: FileFactCacheEnvelope =
        codec::decode_file_facts(&std::fs::read(&entry).map_err(|err| err.to_string())?)?.envelope;
    signed.file_facts.source = "changed semantic source".into();
    std::fs::write(&entry, codec::encode_file_facts(&signed)?).map_err(|err| err.to_string())?;
    if !matches!(file_cache.load_file_facts(&key), CacheLoad::Hit(ref loaded) if loaded.source.as_ref() == "changed semantic source")
    {
        return Err("recomputed valid checksum is integrity, not writer authentication".to_owned());
    }
    Ok(())
}

fn write_invalid_integrity(path: &Path, digest: Option<&str>) -> Result<(), String> {
    let mut value: serde_json::Value =
        serde_json::from_slice(&std::fs::read(path).map_err(|err| err.to_string())?)
            .map_err(|err| err.to_string())?;
    let object = value.as_object_mut().ok_or("envelope must be object")?;
    object.remove("payload_digest");
    if let Some(digest) = digest {
        object.insert("payload_digest".to_owned(), serde_json::json!(digest));
    }
    std::fs::write(
        path,
        serde_json::to_vec(&value).map_err(|err| err.to_string())?,
    )
    .map_err(|err| err.to_string())
}

#[test]
fn integrity_missing_and_bad_digest_reject_all_classified_and_fingerprint_families()
-> Result<(), String> {
    for compact in [false, true] {
        for sharded in [false, true] {
            let scratch = integrity_scratch("digest-families")?;
            let cache = RepoSeamFactCache::at_dir(scratch.0.clone());
            let mut key = empty_state().cache_key();
            if compact {
                key.schema_version = COMPACT_CLASSIFIED_SEAM_CACHE_SCHEMA_VERSION.to_owned();
            }
            let seams = vec![sample_classified(); 2];
            for digest in [None, Some("sha256:bad")] {
                let store_limit = if sharded { 1 } else { 10 };
                cache.store_classified_seams_with_limit_and_fallback(
                    &key,
                    &seams,
                    None,
                    &[PathBuf::from("src/fallback.rs")],
                    store_limit,
                )?;
                let manifest_or_single = if sharded {
                    cache.sharded_manifest_path(&key)
                } else {
                    cache.entry_path(&key)
                };
                write_invalid_integrity(&manifest_or_single, digest)?;
                if !matches!(
                    cache.load_classified_seams_with_fallback(&key)?,
                    CacheLoad::CorruptIgnored { .. }
                ) {
                    return Err(format!(
                        "invalid digest served classified family compact={compact} sharded={sharded}"
                    ));
                }
                // #4475 shipped unsigned nesting-budget generations. Even
                // when copied into the new entry path, their decoded
                // generation must miss before digest admission.
                let invalid_bytes =
                    std::fs::read(&manifest_or_single).map_err(|err| err.to_string())?;
                let previous_outer = if compact { "0.22" } else { "1.15" };
                let previous_generations = if sharded {
                    vec![
                        ("schema_version", previous_outer),
                        ("sharded_cache_schema_version", "0.21"),
                        // #8479: even copied old field-selector entries must miss.
                        ("schema_version", if compact { "0.87" } else { "1.81" }),
                        ("sharded_cache_schema_version", "0.87"),
                        ("schema_version", if compact { "0.88" } else { "1.82" }),
                        ("sharded_cache_schema_version", "0.88"),
                        ("schema_version", if compact { "0.89" } else { "1.83" }),
                        ("sharded_cache_schema_version", "0.89"),
                    ]
                } else {
                    vec![
                        ("schema_version", previous_outer),
                        ("schema_version", if compact { "0.87" } else { "1.81" }),
                        ("schema_version", if compact { "0.88" } else { "1.82" }),
                        ("schema_version", if compact { "0.89" } else { "1.83" }),
                    ]
                };
                for (field, previous) in previous_generations {
                    let mut value: serde_json::Value =
                        serde_json::from_slice(&invalid_bytes).map_err(|err| err.to_string())?;
                    value
                        .as_object_mut()
                        .ok_or("envelope must be object")?
                        .insert(field.to_owned(), serde_json::json!(previous));
                    std::fs::write(
                        &manifest_or_single,
                        serde_json::to_vec(&value).map_err(|err| err.to_string())?,
                    )
                    .map_err(|err| err.to_string())?;
                    if !matches!(
                        cache.load_classified_seams_with_fallback(&key)?,
                        CacheLoad::Miss
                    ) {
                        return Err(format!(
                            "previous classified generation must miss: compact={compact} sharded={sharded} field={field}"
                        ));
                    }
                }
                if sharded {
                    cache.store_classified_seams_with_limit(&key, &seams, None, 1)?;
                    write_invalid_integrity(&cache.sharded_shard_path(&key, 1)?, digest)?;
                    if !matches!(
                        cache.load_classified_seams_with_fallback(&key)?,
                        CacheLoad::CorruptIgnored { .. }
                    ) {
                        return Err("invalid later shard must reject whole set".to_owned());
                    }
                }
            }
        }
    }
    let scratch = integrity_scratch("fingerprint-digest")?;
    let cache = RepoCorpusFingerprintCache::at_dir(scratch.0.clone());
    for digest in [None, Some("sha256:bad")] {
        cache.store(Path::new("/repo"), "fingerprint", "real-content")?;
        let path = cache.entry_path("fingerprint");
        write_invalid_integrity(&path, digest)?;
        if !matches!(
            cache.lookup_detailed(Path::new("/repo"), "fingerprint"),
            CorpusFingerprintLookup::Corrupt(_)
        ) {
            return Err("current fingerprint invalid digest must corrupt".to_owned());
        }
        if !matches!(
            cache.lookup_detailed(Path::new("/foreign"), "fingerprint"),
            CorpusFingerprintLookup::Incompatible(_)
        ) {
            return Err("decoded fingerprint identity invalidates before digest".to_owned());
        }
    }
    Ok(())
}

#[test]
fn integrity_nonempty_cold_warm_work_counts_and_timings_are_bounded() -> Result<(), String> {
    let scratch = integrity_scratch("work")?;
    let cache = RepoSeamFactCache::at_dir(scratch.0.clone());
    let key = empty_state().cache_key();
    let seams = vec![sample_classified(); 32];
    let rounds = 20;
    INTEGRITY_WORK.with(|work| work.set((0, 0, 0)));
    let start = std::time::Instant::now();
    for _ in 0..rounds {
        cache.store_classified_seams_with_limit(&key, &seams, None, 100)?;
    }
    let cold_elapsed = start.elapsed();
    let cold = INTEGRITY_WORK.with(std::cell::Cell::get);
    if cold != (rounds, rounds, rounds) {
        return Err(format!("unexpected actual cold work {cold:?}"));
    }
    INTEGRITY_WORK.with(|work| work.set((0, 0, 0)));
    let start = std::time::Instant::now();
    for _ in 0..rounds {
        match cache.load_classified_seams_with_fallback(&key)? {
            CacheLoad::Hit((loaded, None, fallback))
                if loaded.len() == seams.len() && fallback.is_empty() =>
            {
                if serde_json::to_vec(&loaded).map_err(|err| err.to_string())?
                    != serde_json::to_vec(&seams).map_err(|err| err.to_string())?
                {
                    return Err("warm workload differs from seeded evidence".to_owned());
                }
            }
            other => return Err(format!("nonempty warm workload must hit: {other:?}")),
        }
    }
    let warm_elapsed = start.elapsed();
    let warm = INTEGRITY_WORK.with(std::cell::Cell::get);
    if warm != (rounds, rounds, 0) {
        return Err(format!("unexpected actual warm work {warm:?}"));
    }
    eprintln!(
        "integrity workload: seams={} rounds={rounds} cold(hash,body,envelope)={cold:?} cold_us={} warm(hash,body,envelope)={warm:?} warm_us={} (includes IO; not a speed guarantee)",
        seams.len(),
        cold_elapsed.as_micros(),
        warm_elapsed.as_micros()
    );
    Ok(())
}

#[test]
fn integrity_large_full_and_compact_envelopes_preserve_complete_warm_evidence() -> Result<(), String>
{
    for (compact, count) in [
        (false, CLASSIFIED_SEAM_CACHE_STORE_LIMIT),
        (true, COMPACT_CLASSIFIED_SEAM_CACHE_STORE_LIMIT),
    ] {
        let scratch = integrity_scratch(if compact {
            "large-compact"
        } else {
            "large-full"
        })?;
        let cache = RepoSeamFactCache::at_dir(scratch.0.clone());
        let mut key = empty_state().cache_key();
        if compact {
            key.schema_version = COMPACT_CLASSIFIED_SEAM_CACHE_SCHEMA_VERSION.to_owned();
        }
        let mut seams = vec![sample_classified(); count];
        for (index, seam) in seams.iter_mut().enumerate() {
            seam.evidence.reach.summary = format!("large envelope evidence {index}");
        }
        let fallback = vec![PathBuf::from("src/foo.rs")];
        cache
            .store_classified_seams_with_limit_and_fallback(&key, &seams, None, &fallback, count)?;
        match cache.load_classified_seams_with_fallback(&key)? {
            CacheLoad::Hit((loaded, None, actual_fallback))
                if loaded.len() == count && actual_fallback == fallback =>
            {
                // Compare every record while keeping the comparison buffer to one record.
                for (actual, expected) in loaded.iter().zip(&seams) {
                    if serde_json::to_vec(actual).map_err(|err| err.to_string())?
                        != serde_json::to_vec(expected).map_err(|err| err.to_string())?
                    {
                        return Err(
                            "large warm envelope lost or changed semantic evidence".to_owned()
                        );
                    }
                }
                eprintln!(
                    "large integrity envelope: compact={compact} seams={} complete warm hit (no numeric peak-memory claim)",
                    loaded.len()
                );
            }
            CacheLoad::Hit((loaded, limit, actual_fallback)) => {
                return Err(format!(
                    "large warm envelope mismatch: compact={compact} expected_count={count} actual_count={} limit={limit:?} expected_fallback_count={} actual_fallback_count={}",
                    loaded.len(),
                    fallback.len(),
                    actual_fallback.len()
                ));
            }
            CacheLoad::Miss => return Err("large warm envelope unexpectedly missed".to_owned()),
            CacheLoad::CorruptIgnored { reason } => {
                let bounded_reason: String = reason.chars().take(512).collect();
                return Err(format!("large warm envelope was corrupt: {bounded_reason}"));
            }
        }
    }
    Ok(())
}

/// One minor generation before `current` (`"1.225"` -> `"1.224"`): a
/// schema string an older producer wrote, never equal to `current`.
fn earlier_cache_generation(current: &str) -> Result<String, String> {
    let (major, minor) = current
        .split_once('.')
        .ok_or_else(|| format!("cache generation `{current}` has no minor part"))?;
    let minor: u32 = minor
        .parse()
        .map_err(|err| format!("cache generation `{current}` minor: {err}"))?;
    let earlier = minor
        .checked_sub(1)
        .ok_or_else(|| format!("cache generation `{current}` has no earlier minor"))?;
    Ok(format!("{major}.{earlier}"))
}

#[test]
fn typed_reach_limit_survives_cold_then_warm_and_previous_generation_is_a_miss()
-> Result<(), String> {
    // #5492: the producer-owned `unresolved_reach_limit` is replayed on a
    // warm hit (full and compact envelopes), and an entry an older
    // producer wrote without it, under the generation before the field,
    // is never reused by the current generation's key. The earlier
    // generation is derived from the current one so a later bump cannot
    // leave this literal stale.
    for (compact, current) in [
        (false, CACHE_SCHEMA_VERSION),
        (true, COMPACT_CLASSIFIED_SEAM_CACHE_SCHEMA_VERSION),
    ] {
        let previous = earlier_cache_generation(current)?;
        let scratch = integrity_scratch(if compact {
            "typed-reach-compact"
        } else {
            "typed-reach-full"
        })?;
        let cache = RepoSeamFactCache::at_dir(scratch.0.clone());
        let mut key = empty_state().cache_key();
        key.schema_version = current.to_owned();
        let mut limited = sample_classified();
        limited.evidence.reach = StageEvidence::new(
            StageState::Opaque,
            Confidence::Low,
            "Reach unresolved (rust_trait_dispatch_unresolved): `fmt` is a trait method",
        );
        limited.evidence.unresolved_reach_limit =
            Some(crate::domain::StaticLimitKind::RustTraitDispatchUnresolved);
        let plain = sample_classified();
        let seams = vec![limited.clone(), plain];

        // Cold run stores; the warm run loads the same identity.
        cache.store_classified_seams_with_limit(
            &key,
            &seams,
            None,
            CLASSIFIED_SEAM_CACHE_STORE_LIMIT,
        )?;
        let warm = match cache.load_classified_seams_with_fallback(&key)? {
            CacheLoad::Hit((loaded, None, _)) => loaded,
            other => {
                return Err(format!(
                    "compact={compact}: expected warm Hit, got {other:?}"
                ));
            }
        };
        let limits: Vec<_> = warm
            .iter()
            .map(|seam| seam.evidence.unresolved_reach_limit)
            .collect();
        if limits
            != [
                Some(crate::domain::StaticLimitKind::RustTraitDispatchUnresolved),
                None,
            ]
        {
            return Err(format!(
                "compact={compact}: warm limits differ from cold: {limits:?}"
            ));
        }
        if !warm[0]
            .evidence
            .names_static_limit(crate::domain::StaticLimitKind::RustTraitDispatchUnresolved)
        {
            return Err(format!(
                "compact={compact}: warm evidence lost the typed reach limit"
            ));
        }

        // An older producer's entry: same identity, no typed limit.
        let mut previous_key = key.clone();
        previous_key.schema_version = previous.to_owned();
        let mut stale = limited;
        stale.evidence.unresolved_reach_limit = None;
        cache.store_classified_seams_with_limit(
            &previous_key,
            &[stale],
            None,
            CLASSIFIED_SEAM_CACHE_STORE_LIMIT,
        )?;
        match cache.load_classified_seams_with_fallback(&previous_key)? {
            CacheLoad::Hit((loaded, _, _))
                if loaded[0].evidence.unresolved_reach_limit.is_none() => {}
            other => {
                return Err(format!(
                    "compact={compact}: seed sanity, previous key should read its own entry, got {other:?}"
                ));
            }
        }
        let fresh_dir = integrity_scratch(if compact {
            "typed-reach-compact-fresh"
        } else {
            "typed-reach-full-fresh"
        })?;
        let fresh = RepoSeamFactCache::at_dir(fresh_dir.0.clone());
        fresh.store_classified_seams_with_limit(
            &previous_key,
            &[sample_classified()],
            None,
            CLASSIFIED_SEAM_CACHE_STORE_LIMIT,
        )?;
        match fresh.load_classified_seams_with_fallback(&key)? {
            CacheLoad::Miss => {}
            other => {
                return Err(format!(
                    "compact={compact}: previous-generation entry was reused: {other:?}"
                ));
            }
        }
    }
    Ok(())
}

pub(super) fn empty_state() -> WorkspaceState<'static> {
    WorkspaceState {
        workspace_root: Path::new("/repo"),
        files: &[],
        cfg_features: None,
        config_text: None,
        test_intent_text: None,
        suppressions_text: None,
    }
}

pub(super) fn isolated_dir(label: &str) -> PathBuf {
    std::env::temp_dir().join(format!("ripr-cache-{label}-{}", uuid_like()))
}

/// A git work tree whose `cache/` directory a repository could ship (#7780).
fn work_tree_with_cache_dir(label: &str) -> Result<(PathBuf, PathBuf), String> {
    let root = isolated_dir(label);
    ignore_remove_dir_all(&root);
    let cache_dir = root.join("target").join("ripr").join("cache");
    std::fs::create_dir_all(&cache_dir).map_err(|err| format!("mkdir cache: {err}"))?;
    crate::git::run_git(&root, &["init", "-q"]).map_err(|err| format!("git init: {err}"))?;
    Ok((root, cache_dir))
}

fn track_cache_dir(root: &Path, cache_dir: &Path) -> Result<(), String> {
    // `-f`: the default `.gitignore` of most projects ignores `target/`, but
    // a repository author is free to force-add a planted tree.
    let relative = cache_dir
        .strip_prefix(root)
        .map_err(|err| format!("cache dir outside root: {err}"))?
        .to_string_lossy()
        .into_owned();
    crate::git::run_git(root, &["add", "-f", "--", &relative])
        .map_err(|err| format!("git add: {err}"))?;
    Ok(())
}

/// #17514: the default containment guard judges `target/ripr` and its direct
/// children only, so a link committed at a cache layer directory used to
/// carry hash-named entries outside the workspace.
#[cfg(unix)]
#[test]
fn given_a_cache_layer_linked_outside_when_stores_run_then_nothing_is_written_there()
-> Result<(), String> {
    use crate::analysis::syntax::{RaRustSyntaxAdapter, RustSyntaxAdapter};
    let root = isolated_dir("layer-link-root");
    let outside = isolated_dir("layer-link-outside");
    ignore_remove_dir_all(&root);
    ignore_remove_dir_all(&outside);
    let base = cache_base_dir(&root);
    std::fs::create_dir_all(&base).map_err(|err| format!("mkdir cache: {err}"))?;
    for layer in [CacheLayer::FileFacts, CacheLayer::CorpusFingerprint] {
        let target = outside.join(layer.name());
        std::fs::create_dir_all(&target).map_err(|err| format!("mkdir outside: {err}"))?;
        std::os::unix::fs::symlink(&target, base.join(layer.name()))
            .map_err(|err| format!("symlink: {err}"))?;
    }
    let source = "pub fn f(x: u32) -> u32 { x + 1 }\n";
    let facts = RaRustSyntaxAdapter.summarize_file(Path::new("src/lib.rs"), source)?;
    let key = RepoFileFactCacheKey::new(Path::new("src/lib.rs"), source.as_bytes());
    let file_store = RepoFileFactCache::at(&root).store_file_facts(&key, &facts);
    let corpus_store = RepoCorpusFingerprintCache::at(&root).store(&root, "fingerprint", "hash");
    // A real layer directory below the base stays usable.
    let real_root = isolated_dir("layer-real-root");
    ignore_remove_dir_all(&real_root);
    std::fs::create_dir_all(cache_base_dir(&real_root)).map_err(|err| format!("mkdir: {err}"))?;
    let real_store = RepoCorpusFingerprintCache::at(&real_root).store(&real_root, "fp", "hash");
    let mut escaped = Vec::new();
    for layer in [CacheLayer::FileFacts, CacheLayer::CorpusFingerprint] {
        if std::fs::read_dir(outside.join(layer.name()))
            .map_err(|err| format!("list outside: {err}"))?
            .next()
            .is_some()
        {
            escaped.push(layer.name());
        }
    }
    ignore_remove_dir_all(&root);
    ignore_remove_dir_all(&outside);
    ignore_remove_dir_all(&real_root);
    assert!(
        file_store
            .as_ref()
            .is_err_and(|e| e.message.contains("resolves outside")),
        "file fact store must refuse the linked layer: {:?}",
        file_store.err().map(|e| e.message)
    );
    assert!(
        corpus_store
            .as_ref()
            .is_err_and(|e| e.contains("resolves outside")),
        "corpus fingerprint store must refuse the linked layer: {corpus_store:?}"
    );
    assert!(
        escaped.is_empty(),
        "entries written through links: {escaped:?}"
    );
    real_store
}

#[test]
fn given_cache_entries_tracked_by_git_when_classified_load_runs_then_none_is_admitted()
-> Result<(), String> {
    // #7780: the payload digest is an unkeyed corruption check, so bytes
    // the repository ships are indistinguishable from bytes ripr wrote.
    // Tracked cache files must be refused, not served as analysis.
    let (root, cache_dir) = work_tree_with_cache_dir("tracked-classified")?;
    let key = empty_state().cache_key();
    let seams = vec![sample_classified()];
    RepoSeamFactCache::at_dir(cache_dir.clone())
        .store_classified_seams_with_limit(&key, &seams, None, CLASSIFIED_SEAM_CACHE_STORE_LIMIT)
        .map_err(|err| format!("store should succeed: {err}"))?;
    // Control: the same bytes in an untracked cache of the same work tree
    // are served, so the refusal below is caused by tracking alone.
    let untracked = RepoSeamFactCache::at_dir(cache_dir.clone());
    if !matches!(untracked.load_classified_seams(&key)?, CacheLoad::Hit(_)) {
        return Err("untracked control entry must be a hit".to_owned());
    }
    track_cache_dir(&root, &cache_dir)?;
    let tracked = RepoSeamFactCache::at_dir(cache_dir.clone());
    let outcome = tracked.load_classified_seams_with_fallback(&key)?;
    ignore_remove_dir_all(&root);
    match outcome {
        CacheLoad::CorruptIgnored { reason } if reason.contains("tracked by Git") => Ok(()),
        other => Err(format!("tracked cache must be refused, got {other:?}")),
    }
}

#[test]
fn given_file_fact_entry_tracked_by_git_when_load_runs_then_it_is_not_admitted()
-> Result<(), String> {
    use crate::analysis::syntax::{RaRustSyntaxAdapter, RustSyntaxAdapter};
    let (root, cache_dir) = work_tree_with_cache_dir("tracked-file-facts")?;
    let file = Path::new("src/lib.rs");
    let source = "fn f(x: u32) -> u32 { if x > 0 { x } else { 0 } }\n";
    let facts = RaRustSyntaxAdapter.summarize_file(file, source)?;
    let key = RepoFileFactCacheKey::new(file, source.as_bytes());
    RepoFileFactCache::at_dir(cache_dir.clone()).store_file_facts(&key, &facts)?;
    if !matches!(
        RepoFileFactCache::at_dir(cache_dir.clone()).load_file_facts(&key),
        CacheLoad::Hit(_)
    ) {
        return Err("untracked control entry must be a hit".to_owned());
    }
    track_cache_dir(&root, &cache_dir)?;
    let outcome = RepoFileFactCache::at_dir(cache_dir.clone()).load_file_facts(&key);
    ignore_remove_dir_all(&root);
    match outcome {
        CacheLoad::CorruptIgnored { reason } if reason.contains("tracked by Git") => Ok(()),
        other => Err(format!("tracked entry must be refused, got {other:?}")),
    }
}

/// #12432: the tracked-base advisory names the exact bound untrack
/// command, so the operator can cure the trap instead of only reading
/// about it. The command binds `-C` to the containing work-tree root and
/// passes the repo-relative base pathspec — safe here because every
/// indexed path under the base sits in a registered cache layer.
#[test]
fn given_tracked_cache_base_when_reason_runs_then_it_names_the_bound_untrack_command()
-> Result<(), String> {
    let (root, cache_dir) = work_tree_with_cache_dir("tracked-base-cure")?;
    // Git does not index empty directories: plant the committed entry the
    // trap is about before force-adding the base, under a registered
    // cache layer so the base-wide command owns everything it names.
    let layer_dir = cache_dir.join("repo-file-facts").join("v1");
    std::fs::create_dir_all(&layer_dir).map_err(|err| format!("mkdir layer: {err}"))?;
    std::fs::write(layer_dir.join("committed-entry.json"), "{}")
        .map_err(|err| format!("plant entry: {err}"))?;
    track_cache_dir(&root, &cache_dir)?;
    let reason =
        cache_base_untrusted_reason(&cache_dir).ok_or("tracked base must produce a reason")?;
    ignore_remove_dir_all(&root);
    let expected_pathspec = crate::analysis::artifact_root_pathspec(
        cache_dir
            .strip_prefix(&root)
            .map_err(|err| format!("cache dir outside root: {err}"))?,
    );
    for needle in [
        "tracked by Git",
        "exact untrack command: git -C ",
        &format!("--literal-pathspecs rm --cached -r -- {expected_pathspec}"),
    ] {
        assert!(
            reason.contains(needle),
            "reason missing {needle:?}: {reason}"
        );
    }
    Ok(())
}

/// PR #12582 review control: a relocated cache base that shares its
/// directory with the project's own tracked files keeps the refusal but
/// names NO command — a base-wide `git rm --cached -r` would untrack
/// files ripr neither created nor owns, and a wrong actionable repair
/// signal is worse than a missed advisory.
#[test]
fn given_shared_base_with_non_cache_tracked_files_when_reason_runs_then_no_command_is_named()
-> Result<(), String> {
    let (root, cache_dir) = work_tree_with_cache_dir("shared-base-cure")?;
    // The reviewer's fixture shape: a tracked cache entry AND a tracked
    // non-cache file under the same relocated base.
    let layer_dir = cache_dir.join("repo-file-facts").join("v1");
    std::fs::create_dir_all(&layer_dir).map_err(|err| format!("mkdir layer: {err}"))?;
    std::fs::write(layer_dir.join("entry.json"), "{}")
        .map_err(|err| format!("plant entry: {err}"))?;
    std::fs::write(cache_dir.join("manifest.json"), "{}")
        .map_err(|err| format!("plant non-cache file: {err}"))?;
    track_cache_dir(&root, &cache_dir)?;
    let reason =
        cache_base_untrusted_reason(&cache_dir).ok_or("tracked base must produce a reason")?;
    ignore_remove_dir_all(&root);
    assert!(reason.contains("tracked by Git"), "{reason}");
    assert!(
        !reason.contains("exact untrack command"),
        "shared base must not name a base-wide command: {reason}"
    );
    Ok(())
}

/// #12432 control: an untracked base keeps its silent warm path — no
/// reason, no command. A tracked base outside any Git work tree cannot
/// happen (the tracked answer requires a work tree), so the clause-less
/// degradation is covered by construction.
#[test]
fn given_untracked_cache_base_when_reason_runs_then_no_reason_and_no_command() -> Result<(), String>
{
    let (root, cache_dir) = work_tree_with_cache_dir("untracked-base-cure")?;
    let reason = cache_base_untrusted_reason(&cache_dir);
    ignore_remove_dir_all(&root);
    assert_eq!(reason, None, "untracked base must stay a silent miss");
    Ok(())
}

/// #12432: the emission guard dedupes the run-stable base-class reasons
/// per process — one report per base, a second base still reports — and
/// never touches ordinary per-entry corruption reasons, which keep the
/// per-build count+first-reason line.
#[test]
fn given_base_class_reasons_when_emission_claims_run_then_one_per_base_and_ordinary_never_dedupes()
-> Result<(), String> {
    let label = std::process::id();
    let tracked_a = format!("cache dir /probe/{label}/a {TRACKED_CACHE_BASE_MARKER}, rest");
    let tracked_b = format!("cache dir /probe/{label}/b {TRACKED_CACHE_BASE_MARKER}, rest");
    // First claim per base wins; the byte-identical repeat of the same
    // base (what every later build would carry) is suppressed.
    assert!(claim_base_untrusted_reason_emission(&tracked_a));
    assert!(!claim_base_untrusted_reason_emission(&tracked_a));
    // The second-base control proves a key, not a global mute.
    assert!(claim_base_untrusted_reason_emission(&tracked_b));
    assert!(!claim_base_untrusted_reason_emission(&tracked_b));
    // Ordinary corruption reasons never dedupe here.
    for _ in 0..2 {
        assert!(claim_base_untrusted_reason_emission("read failed"));
    }
    // The not-a-directory classification stays outside the guard.
    let not_a_dir = format!("cache dir is not a directory: /probe/{label}");
    for _ in 0..2 {
        assert!(claim_base_untrusted_reason_emission(&not_a_dir));
    }
    // The unconfirmable class dedupes like the tracked class.
    let unconfirmable =
        format!("cache dir /probe/{label}/c {UNCONFIRMABLE_CACHE_BASE_MARKER} it: err");
    assert!(claim_base_untrusted_reason_emission(&unconfirmable));
    assert!(!claim_base_untrusted_reason_emission(&unconfirmable));
    Ok(())
}

/// The producer's wordings and the classifier share the markers, so a
/// produced reason always classifies as base-class and a drifted wording
/// fails here instead of silently deduping (or not) at the emission sites.
#[test]
fn given_produced_base_reasons_when_classified_then_both_classes_match() -> Result<(), String> {
    let (root, cache_dir) = work_tree_with_cache_dir("classify-tracked")?;
    std::fs::write(cache_dir.join("committed-entry.json"), "{}")
        .map_err(|err| format!("plant entry: {err}"))?;
    track_cache_dir(&root, &cache_dir)?;
    let tracked =
        cache_base_untrusted_reason(&cache_dir).ok_or("tracked base must produce a reason")?;
    ignore_remove_dir_all(&root);
    assert!(is_base_untrusted_reason(&tracked), "{tracked}");
    let unconfirmable =
        format!("cache dir /x {UNCONFIRMABLE_CACHE_BASE_MARKER} it holds no tracked files: boom");
    assert!(is_base_untrusted_reason(&unconfirmable), "{unconfirmable}");
    for ordinary in [
        "read failed",
        "cache dir is not a directory: /x",
        "sharded manifest expected 1 shards but listed 2",
    ] {
        assert!(
            !is_base_untrusted_reason(ordinary),
            "ordinary reason must not dedupe: {ordinary}"
        );
    }
    Ok(())
}

fn scoped_sample_inventory() -> PersistedScopedInventory {
    PersistedScopedInventory {
        classified: Vec::new(),
        classified_seams_considered: 0,
        total_rust_files: 1,
        total_production_files: 1,
        scoped_production_files: Vec::new(),
        changed_production_files: Vec::new(),
        parser_declined_files: Vec::new(),
        immediate_caller_files: Vec::new(),
        unevaluated_seams: 0,
        repo_seam_limit: PersistedSeamLimit::NotComputed,
    }
}

#[test]
fn given_scoped_inventory_entries_tracked_by_git_when_load_or_store_runs_then_both_refuse()
-> Result<(), String> {
    let (root, cache_dir) = work_tree_with_cache_dir("tracked-scoped")?;
    let key = empty_state().cache_key();
    let untracked = RepoScopedInventoryCache::at_dir(cache_dir.clone());
    untracked.store(&key, b"id", scoped_sample_inventory())?;
    // Control: untracked, the same entry is served.
    if !matches!(untracked.load(&key, b"id"), CacheLoad::Hit(_)) {
        return Err("untracked control entry must be a hit".to_owned());
    }
    track_cache_dir(&root, &cache_dir)?;
    let tracked = RepoScopedInventoryCache::at_dir(cache_dir.clone());
    let loaded = tracked.load(&key, b"id");
    let stored = tracked.store(&key, b"id", scoped_sample_inventory());
    ignore_remove_dir_all(&root);
    match loaded {
        CacheLoad::CorruptIgnored { reason } if reason.contains("tracked by Git") => {}
        other => return Err(format!("tracked entry must be refused, got {other:?}")),
    }
    match stored {
        Err(reason) if reason.contains("tracked by Git") => Ok(()),
        other => Err(format!(
            "store into a tracked root must fail, got {other:?}"
        )),
    }
}

#[test]
fn given_cache_base_is_a_regular_file_when_scoped_inventory_runs_then_both_refuse()
-> Result<(), String> {
    let dir = isolated_dir("scoped-base-is-file");
    ignore_remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).map_err(|err| format!("fixture setup failed: {err}"))?;
    let base = dir.join("cache-is-a-file");
    std::fs::write(&base, "not a directory\n")
        .map_err(|err| format!("fixture setup failed: {err}"))?;
    let cache = RepoScopedInventoryCache::at_dir(base.clone());
    let key = empty_state().cache_key();
    let expected = format!("cache dir is not a directory: {}", base.display());
    let loaded = cache.load(&key, b"id");
    let stored = cache.store(&key, b"id", scoped_sample_inventory());
    ignore_remove_dir_all(&dir);
    match loaded {
        CacheLoad::CorruptIgnored { reason } if reason == expected => {}
        other => return Err(format!("expected the base-is-file reason, got {other:?}")),
    }
    match stored {
        Err(reason) if reason == expected => Ok(()),
        other => Err(format!(
            "store must fail with the same reason, got {other:?}"
        )),
    }
}

#[test]
fn production_constructors_probe_the_cache_base_they_resolve() {
    // The tracked-cache gate probes `base`; every production constructor
    // must hand it the same root `RIPR_CACHE_DIR` / the default resolves,
    // or the gate would inspect a directory the entries do not live in.
    let root = isolated_dir("constructor-base");
    let expected = cache_base_dir(&root);
    assert_eq!(RepoFileFactCache::at(&root).base, expected);
    assert_eq!(RepoSeamFactCache::at(&root).base, expected);
    assert_eq!(
        RepoSeamFactCache::at_compact_classified(&root).base,
        expected
    );
}

#[test]
fn given_cache_outside_any_work_tree_when_load_runs_then_entries_are_still_served()
-> Result<(), String> {
    // Not every cache sits in a repository (`RIPR_CACHE_DIR`, extracted
    // trees); a plain directory must keep its warm path.
    let dir = isolated_dir("outside-work-tree");
    ignore_remove_dir_all(&dir);
    let key = empty_state().cache_key();
    RepoSeamFactCache::at_dir(dir.clone())
        .store_classified_seams_with_limit(
            &key,
            &[sample_classified()],
            None,
            CLASSIFIED_SEAM_CACHE_STORE_LIMIT,
        )
        .map_err(|err| format!("store should succeed: {err}"))?;
    let outcome = RepoSeamFactCache::at_dir(dir.clone()).load_classified_seams(&key)?;
    ignore_remove_dir_all(&dir);
    match outcome {
        CacheLoad::Hit(_) => Ok(()),
        other => Err(format!("plain directory must stay warm, got {other:?}")),
    }
}

#[test]
fn given_no_cache_when_load_runs_then_miss_is_returned() -> Result<(), String> {
    let dir = isolated_dir("cold");
    ignore_remove_dir_all(&dir);
    let cache = RepoSeamFactCache::at_dir(dir);
    let key = empty_state().cache_key();
    match cache.load_classified_seams(&key)? {
        CacheLoad::Miss => Ok(()),
        other => Err(format!("expected Miss on missing cache dir, got {other:?}")),
    }
}

#[test]
fn given_unchanged_inputs_when_cache_is_warm_then_classified_seams_are_reused() -> Result<(), String>
{
    let dir = isolated_dir("warm");
    ignore_remove_dir_all(&dir);
    let cache = RepoSeamFactCache::at_dir(dir.clone());
    let key = empty_state().cache_key();
    let seams = vec![sample_classified()];
    cache
        .store_classified_seams_with_limit(&key, &seams, None, CLASSIFIED_SEAM_CACHE_STORE_LIMIT)
        .map_err(|err| format!("store should succeed: {err}"))?;
    let result = match cache.load_classified_seams(&key)? {
        CacheLoad::Hit((loaded, limit_info)) => {
            if loaded.len() != seams.len() {
                Err(format!(
                    "warm path should return stored seams, got {} vs {}",
                    loaded.len(),
                    seams.len()
                ))
            } else if loaded[0].seam.id().as_str() != seams[0].seam.id().as_str() {
                Err(format!(
                    "round-trip should preserve seam id, got {} vs {}",
                    loaded[0].seam.id().as_str(),
                    seams[0].seam.id().as_str()
                ))
            } else if loaded[0].class != seams[0].class {
                Err(format!(
                    "round-trip should preserve class, got {:?} vs {:?}",
                    loaded[0].class, seams[0].class
                ))
            } else if limit_info.is_some() {
                Err(format!(
                    "complete run should store None limit_info, got {limit_info:?}"
                ))
            } else {
                Ok(())
            }
        }
        other => Err(format!("expected Hit on warm cache, got {other:?}")),
    };
    ignore_remove_dir_all(&dir);
    result
}

#[test]
fn given_fallback_cache_entry_when_warm_load_runs_then_provenance_is_replayed() -> Result<(), String>
{
    let dir = isolated_dir("fallback-provenance");
    ignore_remove_dir_all(&dir);
    let cache = RepoSeamFactCache::at_dir(dir.clone());
    let key = empty_state().cache_key();
    let fallback_files = vec![PathBuf::from("src/z.rs"), PathBuf::from("src/a.rs")];
    cache
        .store_classified_seams_with_limit_and_fallback(
            &key,
            &[sample_classified()],
            None,
            &fallback_files,
            CLASSIFIED_SEAM_CACHE_STORE_LIMIT,
        )
        .map_err(|err| format!("store fallback provenance: {err}"))?;

    let result = match cache.load_classified_seams_with_fallback(&key)? {
        CacheLoad::Hit((_, None, loaded_files)) => {
            if loaded_files != fallback_files {
                Err(format!(
                    "warm cache must replay fallback files, got {loaded_files:?}"
                ))
            } else {
                Ok(())
            }
        }
        other => Err(format!(
            "expected fallback provenance cache hit, got {other:?}"
        )),
    };
    ignore_remove_dir_all(&dir);
    result
}

#[test]
fn given_large_classified_entry_when_cache_store_runs_then_shards_are_written() -> Result<(), String>
{
    let dir = isolated_dir("large-shard");
    ignore_remove_dir_all(&dir);
    let cache = RepoSeamFactCache::at_dir(dir.clone());
    let key = empty_state().cache_key();
    let seams = vec![sample_classified(); 2];
    let status = cache
        .store_classified_seams_with_limit(&key, &seams, None, 1)
        .map_err(|err| format!("large classified seam cache should shard: {err}"))?;

    assert_eq!(status.label, "sharded_ok_seams_2_shards_2_limit_1");
    assert!(
        !cache.entry_path(&key).exists(),
        "sharded cache store should not write a monolithic classified seam entry"
    );
    assert!(
        cache.sharded_manifest_path(&key).exists(),
        "sharded cache store should write a manifest"
    );
    assert!(
        cache
            .sharded_shard_path(&key, 0)
            .ok()
            .is_some_and(|path| path.exists()),
        "sharded cache store should write the first shard"
    );
    assert!(
        cache
            .sharded_shard_path(&key, 1)
            .ok()
            .is_some_and(|path| path.exists()),
        "sharded cache store should write the second shard"
    );

    match cache.load_classified_seams(&key)? {
        CacheLoad::Hit((loaded, _)) if loaded.len() == 2 => {}
        other => return Err(format!("expected sharded cache hit, got {other:?}")),
    }

    ignore_remove_dir_all(&dir);
    Ok(())
}

#[test]
fn classified_cache_store_limit_rejects_zero_direct_limit() -> Result<(), String> {
    let dir = isolated_dir("zero-limit");
    ignore_remove_dir_all(&dir);
    let cache = RepoSeamFactCache::at_dir(dir.clone());
    let key = empty_state().cache_key();
    let err = match cache.store_classified_seams_with_limit(&key, &[sample_classified()], None, 0) {
        Ok(status) => {
            return Err(format!(
                "zero direct cache limit should fail, got {}",
                status.label
            ));
        }
        Err(err) => err,
    };

    assert!(
        err.contains("positive"),
        "zero direct cache limit should produce positive-limit diagnostic: {err}"
    );

    ignore_remove_dir_all(&dir);
    Ok(())
}

#[test]
fn classified_cache_store_limit_defaults_to_20k_when_env_missing() -> Result<(), String> {
    let limit = classified_seam_cache_store_limit_from_env(Err(std::env::VarError::NotPresent))?;

    assert_eq!(limit, CLASSIFIED_SEAM_CACHE_STORE_LIMIT);
    Ok(())
}

#[test]
fn classified_cache_store_limit_accepts_positive_env_override() -> Result<(), String> {
    let limit = classified_seam_cache_store_limit_from_env(Ok("25000".to_string()))?;

    assert_eq!(limit, 25_000);
    Ok(())
}

#[test]
fn classified_cache_store_limit_rejects_invalid_env_override() -> Result<(), String> {
    for value in ["", "0", "not-a-number"] {
        let err = match classified_seam_cache_store_limit_from_env(Ok(value.to_string())) {
            Ok(limit) => {
                return Err(format!(
                    "invalid classified cache env value {value:?} should fail, got limit {limit}"
                ));
            }
            Err(err) => err,
        };
        assert!(
            err.contains(CLASSIFIED_SEAM_CACHE_STORE_LIMIT_ENV),
            "diagnostic should name env var for {value:?}: {err}"
        );
        assert!(
            err.contains("positive integer"),
            "diagnostic should describe expected value for {value:?}: {err}"
        );
    }
    Ok(())
}

#[test]
fn classified_cache_store_limit_can_be_raised_for_large_entries() -> Result<(), String> {
    let dir = isolated_dir("classified-raised-limit");
    ignore_remove_dir_all(&dir);
    let cache = RepoSeamFactCache::at_dir(dir.clone());
    let key = empty_state().cache_key();
    let seams = vec![sample_classified(); 2];

    cache
        .store_classified_seams_with_limit(&key, &seams, None, 2)
        .map_err(|err| format!("raised classified cache limit should allow store: {err}"))?;

    match cache.load_classified_seams(&key)? {
        CacheLoad::Hit((loaded, _)) if loaded.len() == 2 => {}
        other => {
            return Err(format!(
                "expected classified cache hit after raised limit: {other:?}"
            ));
        }
    }

    ignore_remove_dir_all(&dir);
    Ok(())
}

#[test]
fn compact_cache_store_limit_defaults_to_100k_when_env_missing() -> Result<(), String> {
    let limit =
        compact_classified_seam_cache_store_limit_from_env(Err(std::env::VarError::NotPresent))?;

    assert_eq!(limit, COMPACT_CLASSIFIED_SEAM_CACHE_STORE_LIMIT);
    Ok(())
}

#[test]
fn compact_cache_store_limit_accepts_positive_env_override() -> Result<(), String> {
    let limit = compact_classified_seam_cache_store_limit_from_env(Ok("200000".to_string()))?;

    assert_eq!(limit, 200_000);
    Ok(())
}

#[test]
fn compact_cache_store_limit_rejects_invalid_env_override() -> Result<(), String> {
    for value in ["", "0", "not-a-number"] {
        let err = match compact_classified_seam_cache_store_limit_from_env(Ok(value.to_string())) {
            Ok(limit) => {
                return Err(format!(
                    "invalid compact cache env value {value:?} should fail, got limit {limit}"
                ));
            }
            Err(err) => err,
        };
        assert!(
            err.contains(COMPACT_CLASSIFIED_SEAM_CACHE_STORE_LIMIT_ENV),
            "diagnostic should name env var for {value:?}: {err}"
        );
        assert!(
            err.contains("positive integer"),
            "diagnostic should describe expected value for {value:?}: {err}"
        );
    }
    Ok(())
}

#[test]
fn compact_cache_store_limit_controls_shard_size() -> Result<(), String> {
    let dir = isolated_dir("compact-large-shard");
    ignore_remove_dir_all(&dir);
    let cache = RepoSeamFactCache::at_dir(dir.clone());
    let key = empty_state().cache_key();
    let seams = vec![sample_classified(); 2];

    let status = cache
        .store_compact_classified_seams_with_limit(&key, &seams, 1)
        .map_err(|err| format!("configured compact cache limit should shard: {err}"))?;

    assert_eq!(status.label, "sharded_ok_seams_2_shards_2_limit_1");
    assert!(
        !cache.entry_path(&key).exists(),
        "sharded compact cache store should not write a monolithic entry"
    );
    match cache.load_classified_seams(&key)? {
        CacheLoad::Hit((loaded, _)) if loaded.len() == 2 => {}
        other => return Err(format!("expected compact sharded cache hit: {other:?}")),
    }

    ignore_remove_dir_all(&dir);
    Ok(())
}

#[test]
fn given_missing_sharded_cache_file_when_loading_then_corrupt_ignored_is_reported()
-> Result<(), String> {
    let dir = isolated_dir("missing-shard");
    ignore_remove_dir_all(&dir);
    let cache = RepoSeamFactCache::at_dir(dir.clone());
    let key = empty_state().cache_key();
    let seams = vec![sample_classified(); 2];

    cache
        .store_classified_seams_with_limit(&key, &seams, None, 1)
        .map_err(|err| format!("large classified seam cache should shard: {err}"))?;
    std::fs::remove_file(cache.sharded_shard_path(&key, 1)?)
        .map_err(|err| format!("remove shard fixture: {err}"))?;

    match cache.load_classified_seams(&key)? {
        CacheLoad::CorruptIgnored { reason } => {
            assert!(
                reason.contains("missing sharded cache file"),
                "missing shard should be named in corrupt reason: {reason}"
            );
        }
        other => {
            return Err(format!(
                "expected CorruptIgnored for missing sharded cache file, got {other:?}"
            ));
        }
    }

    ignore_remove_dir_all(&dir);
    Ok(())
}

#[test]
fn compact_cache_store_limit_can_be_raised_for_large_entries() -> Result<(), String> {
    let dir = isolated_dir("compact-raised-limit");
    ignore_remove_dir_all(&dir);
    let cache = RepoSeamFactCache::at_dir(dir.clone());
    let key = empty_state().cache_key();
    let seams = vec![sample_classified(); 2];

    cache
        .store_compact_classified_seams_with_limit(&key, &seams, 2)
        .map_err(|err| format!("raised compact cache limit should allow store: {err}"))?;

    match cache.load_classified_seams(&key)? {
        CacheLoad::Hit((loaded, _)) if loaded.len() == 2 => {}
        other => {
            return Err(format!(
                "expected compact cache hit after raised limit: {other:?}"
            ));
        }
    }

    ignore_remove_dir_all(&dir);
    Ok(())
}

#[test]
fn given_changed_file_content_hash_when_cache_is_loaded_then_old_entry_is_treated_as_miss()
-> Result<(), String> {
    let dir = isolated_dir("changed");
    ignore_remove_dir_all(&dir);
    let cache = RepoSeamFactCache::at_dir(dir.clone());
    let path = PathBuf::from("src/foo.rs");
    let original_files = [(path.clone(), b"fn foo() {}\n".to_vec())];
    let original_key = WorkspaceState {
        workspace_root: Path::new("/repo"),
        files: &original_files,
        cfg_features: None,
        config_text: None,
        test_intent_text: None,
        suppressions_text: None,
    }
    .cache_key();
    cache
        .store_classified_seams_with_limit(
            &original_key,
            &[sample_classified()],
            None,
            CLASSIFIED_SEAM_CACHE_STORE_LIMIT,
        )
        .map_err(|err| format!("store original: {err}"))?;
    let new_files = [(path, b"fn foo() { let x = 1; }\n".to_vec())];
    let new_key = WorkspaceState {
        workspace_root: Path::new("/repo"),
        files: &new_files,
        cfg_features: None,
        config_text: None,
        test_intent_text: None,
        suppressions_text: None,
    }
    .cache_key();
    if original_key.files_content_hash == new_key.files_content_hash {
        return Err("different file content must produce different files_content_hash".into());
    }
    let result = match cache.load_classified_seams(&new_key)? {
        CacheLoad::Miss => Ok(()),
        other => Err(format!(
            "expected Miss after file content change, got {other:?}"
        )),
    };
    ignore_remove_dir_all(&dir);
    result
}

#[test]
fn python_project_marker_presence_changes_cache_identity() -> Result<(), String> {
    let root = isolated_dir("python-project-marker-inputs");
    ignore_remove_dir_all(&root);
    std::fs::create_dir_all(&root).map_err(|err| format!("create workspace: {err}"))?;
    let cache_key = || {
        WorkspaceState {
            workspace_root: &root,
            files: &[],
            cfg_features: None,
            config_text: None,
            test_intent_text: None,
            suppressions_text: None,
        }
        .cache_key()
    };
    let baseline = cache_key();

    for marker in PYTHON_PROJECT_MARKERS {
        let marker_path = root.join(marker);
        std::fs::write(&marker_path, "first").map_err(|err| format!("write {marker}: {err}"))?;
        let present = cache_key();
        assert_ne!(
            baseline.workspace_manifests_hash, present.workspace_manifests_hash,
            "creating {marker} must invalidate the cache identity"
        );
        assert_ne!(baseline.filename(), present.filename());

        std::fs::write(&marker_path, "second").map_err(|err| format!("rewrite {marker}: {err}"))?;
        let edited = cache_key();
        assert_eq!(
            present.workspace_manifests_hash, edited.workspace_manifests_hash,
            "Python detection consumes {marker} presence, not contents"
        );

        std::fs::remove_file(&marker_path).map_err(|err| format!("remove {marker}: {err}"))?;
        let removed = cache_key();
        assert_eq!(
            baseline.workspace_manifests_hash, removed.workspace_manifests_hash,
            "removing {marker} must restore the baseline identity"
        );
    }

    ignore_remove_dir_all(&root);
    Ok(())
}

#[cfg(feature = "lang-typescript")]
#[test]
fn typescript_detection_inputs_change_cache_identity() -> Result<(), String> {
    let root = isolated_dir("typescript-detection-inputs");
    ignore_remove_dir_all(&root);
    std::fs::create_dir_all(root.join("src")).map_err(|err| format!("create src: {err}"))?;
    let cache_key = || {
        WorkspaceState {
            workspace_root: &root,
            files: &[],
            cfg_features: None,
            config_text: None,
            test_intent_text: None,
            suppressions_text: None,
        }
        .cache_key()
    };
    let baseline = cache_key();

    let marker = root.join("tsconfig.json");
    std::fs::write(&marker, "{}").map_err(|err| format!("write marker: {err}"))?;
    let with_marker = cache_key();
    assert_ne!(
        baseline.workspace_manifests_hash,
        with_marker.workspace_manifests_hash
    );
    std::fs::write(&marker, "{\"a\":1}").map_err(|err| format!("rewrite marker: {err}"))?;
    assert_eq!(
        with_marker.workspace_manifests_hash,
        cache_key().workspace_manifests_hash,
        "content-only edits preserve the presence identity"
    );
    std::fs::remove_file(&marker).map_err(|err| format!("remove marker: {err}"))?;
    assert_eq!(
        baseline.workspace_manifests_hash,
        cache_key().workspace_manifests_hash
    );

    std::fs::write(root.join("src/api.generated.ts"), "x")
        .map_err(|err| format!("write generated: {err}"))?;
    assert_eq!(
        baseline.workspace_manifests_hash,
        cache_key().workspace_manifests_hash,
        "generated TypeScript does not participate"
    );
    let source = root.join("src/app.ts");
    std::fs::write(&source, "x").map_err(|err| format!("write source: {err}"))?;
    assert_ne!(
        baseline.workspace_manifests_hash,
        cache_key().workspace_manifests_hash
    );
    std::fs::remove_file(&source).map_err(|err| format!("remove source: {err}"))?;
    std::fs::remove_file(root.join("src/api.generated.ts"))
        .map_err(|err| format!("remove generated: {err}"))?;
    assert_eq!(
        baseline.workspace_manifests_hash,
        cache_key().workspace_manifests_hash
    );

    ignore_remove_dir_all(&root);
    Ok(())
}

#[cfg(feature = "lang-typescript")]
#[test]
fn package_led_javascript_root_changes_cache_identity() -> Result<(), String> {
    let root = isolated_dir("javascript-led-root");
    ignore_remove_dir_all(&root);
    std::fs::create_dir_all(&root).map_err(|err| format!("create workspace: {err}"))?;
    let identity = || hash_workspace_manifests(&root);
    let cargo_only = hash_named_workspace_files(&root, "Cargo.toml");

    // JavaScript with no manifest is not detected: the identity stays the
    // bare Cargo identity (the early-return path), byte for byte.
    std::fs::write(root.join("index.js"), "x").map_err(|err| format!("write index: {err}"))?;
    assert!(!detect_javascript_led_root(&root));
    assert_eq!(identity(), cargo_only);

    let manifest = root.join("package.json");
    std::fs::write(&manifest, "{}").map_err(|err| format!("write package.json: {err}"))?;
    assert!(detect_javascript_led_root(&root));
    let with_manifest = identity();
    assert_ne!(with_manifest, cargo_only, "package.json creation flips it");

    std::fs::write(&manifest, "{\"name\":\"edited\"}")
        .map_err(|err| format!("rewrite package.json: {err}"))?;
    assert_eq!(
        with_manifest,
        identity(),
        "content-only package.json edits preserve the presence identity"
    );

    std::fs::remove_file(&manifest).map_err(|err| format!("remove package.json: {err}"))?;
    assert_eq!(identity(), cargo_only, "package.json deletion restores it");

    // A manifest alone is not a marker either.
    std::fs::remove_file(root.join("index.js")).map_err(|err| format!("remove: {err}"))?;
    std::fs::write(&manifest, "{}").map_err(|err| format!("write package.json: {err}"))?;
    assert_eq!(identity(), cargo_only);

    // #11419/#17738: each package-led source directory (`src/`, `lib/`, `test/`,
    // `tests/`, `__tests__/`) participates in the identity, mirroring the detector's
    // own per-directory coverage — not just the root source.
    for dir in ["src", "lib", "test", "tests", "__tests__"] {
        let source = root.join(dir).join("present.js");
        std::fs::create_dir_all(root.join(dir)).map_err(|err| format!("create {dir}: {err}"))?;
        std::fs::write(&source, "x").map_err(|err| format!("write {dir}: {err}"))?;
        assert!(
            detect_javascript_led_root(&root),
            "{dir}/ source selects the adapter"
        );
        assert_ne!(
            identity(),
            cargo_only,
            "creating the first {dir} source must invalidate the cache identity"
        );

        std::fs::remove_file(&source).map_err(|err| format!("remove {dir}: {err}"))?;
        assert_eq!(
            identity(),
            cargo_only,
            "removing the last {dir} source must restore the baseline identity"
        );

        // Nested sources are covered by the recursive detector walk.
        let nested = root.join(dir).join("pkg").join("nested.js");
        std::fs::create_dir_all(root.join(dir).join("pkg"))
            .map_err(|err| format!("create {dir}/pkg: {err}"))?;
        std::fs::write(&nested, "x").map_err(|err| format!("write {dir}/pkg: {err}"))?;
        assert_ne!(
            identity(),
            cargo_only,
            "nested {dir} sources participate in detection identity"
        );
        std::fs::remove_file(&nested).map_err(|err| format!("remove nested {dir}: {err}"))?;
    }

    ignore_remove_dir_all(&root);
    Ok(())
}

#[test]
fn flat_python_presence_changes_detection_cache_identity() -> Result<(), String> {
    let root = isolated_dir("flat-python-presence");
    std::fs::create_dir_all(&root).map_err(|err| format!("mkdir: {err}"))?;
    let baseline = hash_workspace_manifests(&root);
    let source = root.join("shop.py");
    std::fs::write(&source, "first").map_err(|err| format!("write: {err}"))?;
    let present = hash_workspace_manifests(&root);
    assert_ne!(baseline, present);
    std::fs::write(&source, "second").map_err(|err| format!("edit: {err}"))?;
    assert_eq!(present, hash_workspace_manifests(&root));
    std::fs::write(root.join("test_shop.py"), "test").map_err(|err| format!("test: {err}"))?;
    std::fs::remove_file(&source).map_err(|err| format!("remove source: {err}"))?;
    assert_eq!(present, hash_workspace_manifests(&root));
    std::fs::remove_file(root.join("test_shop.py")).map_err(|err| format!("remove test: {err}"))?;
    std::fs::write(root.join("generated_shop.py"), "ignored")
        .map_err(|err| format!("generated: {err}"))?;
    assert_eq!(baseline, hash_workspace_manifests(&root));
    ignore_remove_dir_all(&root);
    Ok(())
}

#[test]
fn python_source_dir_presence_changes_cache_identity() -> Result<(), String> {
    let root = isolated_dir("python-source-dir-inputs");
    ignore_remove_dir_all(&root);
    std::fs::create_dir_all(&root).map_err(|err| format!("create workspace: {err}"))?;
    let cache_key = || {
        WorkspaceState {
            workspace_root: &root,
            files: &[],
            cfg_features: None,
            config_text: None,
            test_intent_text: None,
            suppressions_text: None,
        }
        .cache_key()
    };
    let baseline = cache_key();

    for dir in PYTHON_SOURCE_DIR_MARKERS {
        std::fs::create_dir_all(root.join(dir)).map_err(|err| format!("create {dir}: {err}"))?;
        let source_file = root.join(dir).join("pricing.py");
        std::fs::write(&source_file, "first").map_err(|err| format!("write {dir}: {err}"))?;
        let present = cache_key();
        assert_ne!(
            baseline.workspace_manifests_hash, present.workspace_manifests_hash,
            "creating the first {dir} source must invalidate the cache identity"
        );
        assert_ne!(baseline.filename(), present.filename());

        std::fs::write(&source_file, "second").map_err(|err| format!("rewrite {dir}: {err}"))?;
        let edited = cache_key();
        assert_eq!(
            present.workspace_manifests_hash, edited.workspace_manifests_hash,
            "Python detection consumes {dir} source presence, not contents"
        );

        std::fs::remove_file(&source_file).map_err(|err| format!("remove {dir}: {err}"))?;
        let removed = cache_key();
        assert_eq!(
            baseline.workspace_manifests_hash, removed.workspace_manifests_hash,
            "removing the last {dir} source must restore the baseline identity"
        );

        // Nested sources are covered by recursive detection.
        std::fs::create_dir_all(root.join(dir).join("pkg"))
            .map_err(|err| format!("create {dir}/pkg: {err}"))?;
        let nested_file = root.join(dir).join("pkg").join("mod.py");
        std::fs::write(&nested_file, "x").map_err(|err| format!("write {dir}/pkg: {err}"))?;
        let nested = cache_key();
        assert_ne!(
            baseline.workspace_manifests_hash, nested.workspace_manifests_hash,
            "nested {dir} sources participate in detection identity"
        );
        std::fs::remove_file(&nested_file).map_err(|err| format!("remove {dir}/pkg: {err}"))?;
    }

    // Generated and excluded-directory files are not detection inputs,
    // so they must not invalidate the identity either.
    std::fs::create_dir_all(root.join("src").join(".venv"))
        .map_err(|err| format!("create src/.venv: {err}"))?;
    std::fs::write(root.join("src").join("client_pb2.py"), "x")
        .map_err(|err| format!("write generated: {err}"))?;
    std::fs::write(root.join("src").join(".venv").join("lib.py"), "x")
        .map_err(|err| format!("write excluded: {err}"))?;
    let irrelevant = cache_key();
    assert_eq!(
        baseline.workspace_manifests_hash, irrelevant.workspace_manifests_hash,
        "generated and excluded-directory sources never change detection"
    );

    ignore_remove_dir_all(&root);
    Ok(())
}

#[test]
fn workspace_manifest_and_lockfile_changes_change_cache_identity() -> Result<(), String> {
    let root = isolated_dir("workspace-inputs");
    ignore_remove_dir_all(&root);
    std::fs::create_dir_all(&root).map_err(|err| format!("create workspace: {err}"))?;
    std::fs::write(root.join("Cargo.toml"), "[workspace]\nmembers = []\n")
        .map_err(|err| format!("write manifest: {err}"))?;
    std::fs::write(root.join("Cargo.lock"), "version = 4\n")
        .map_err(|err| format!("write lockfile: {err}"))?;
    let files: [(PathBuf, Vec<u8>); 0] = [];
    let baseline = WorkspaceState {
        workspace_root: &root,
        files: &files,
        cfg_features: None,
        config_text: None,
        test_intent_text: None,
        suppressions_text: None,
    }
    .cache_key();

    std::fs::write(
        root.join("Cargo.toml"),
        "[workspace]\nmembers = [\"crate\"]\n",
    )
    .map_err(|err| format!("change manifest: {err}"))?;
    std::fs::write(root.join("Cargo.lock"), "version = 4\n# changed\n")
        .map_err(|err| format!("change lockfile: {err}"))?;
    let updated = WorkspaceState {
        workspace_root: &root,
        files: &files,
        cfg_features: None,
        config_text: None,
        test_intent_text: None,
        suppressions_text: None,
    }
    .cache_key();

    assert_ne!(
        baseline.workspace_manifests_hash,
        updated.workspace_manifests_hash
    );
    assert_ne!(baseline.lockfile_hash, updated.lockfile_hash);
    assert_ne!(baseline.filename(), updated.filename());
    ignore_remove_dir_all(&root);
    Ok(())
}

/// #15040: a workspace member outside the root is read by classification
/// but is not in the corpus, so the production key must move when that
/// member's trait names or manifest move. An edit there that declares no
/// trait is the control: it keeps the key, so the entry is still reused.
#[test]
fn out_of_root_member_changes_change_cache_identity() -> Result<(), String> {
    let base = isolated_dir("out-of-root-member");
    ignore_remove_dir_all(&base);
    let root = base.join("ws");
    let shared = base.join("shared");
    std::fs::create_dir_all(&root).map_err(|err| format!("create workspace: {err}"))?;
    std::fs::create_dir_all(shared.join("src")).map_err(|err| format!("create member: {err}"))?;
    std::fs::write(
        root.join("Cargo.toml"),
        "[workspace]\nmembers = [\"../shared\"]\n",
    )
    .map_err(|err| format!("write manifest: {err}"))?;
    std::fs::write(shared.join("Cargo.toml"), "[package]\nname = \"shared\"\n")
        .map_err(|err| format!("write member manifest: {err}"))?;
    std::fs::write(shared.join("src/lib.rs"), "pub use std::fmt::Display;\n")
        .map_err(|err| format!("write member source: {err}"))?;
    let files: [(PathBuf, Vec<u8>); 0] = [];
    let key = || {
        WorkspaceState {
            workspace_root: &root,
            files: &files,
            cfg_features: None,
            config_text: None,
            test_intent_text: None,
            suppressions_text: None,
        }
        .cache_key()
    };
    let baseline = key();
    assert_eq!(baseline.filename(), key().filename());

    std::fs::write(shared.join("src/helper.rs"), "pub fn helper() {}\n")
        .map_err(|err| format!("write non-trait edit: {err}"))?;
    assert_eq!(
        baseline.filename(),
        key().filename(),
        "an edit that declares no trait keeps the key"
    );

    std::fs::write(
        shared.join("src/declares.rs"),
        "pub trait Display {\n    fn fmt(&self);\n}\n",
    )
    .map_err(|err| format!("write trait: {err}"))?;
    let declared = key();
    assert_ne!(
        baseline.workspace_manifests_hash,
        declared.workspace_manifests_hash
    );
    assert_ne!(baseline.filename(), declared.filename());

    std::fs::write(shared.join("Cargo.toml"), "[package]\nname = \"renamed\"\n")
        .map_err(|err| format!("change member manifest: {err}"))?;
    let renamed = key();
    assert_ne!(
        declared.workspace_manifests_hash,
        renamed.workspace_manifests_hash
    );
    assert_ne!(declared.filename(), renamed.filename());
    ignore_remove_dir_all(&base);
    Ok(())
}

/// (#2823) The portable identity fails closed: collected paths are
/// root-relative by construction (the collector strips the checkout
/// root), so a path that is still absolute means the strip missed, and
/// the whole identity must degrade to `None` instead of hashing the
/// root-bound absolute spelling into a supposedly portable identity.
#[test]
fn workspace_relative_file_identity_fails_closed_on_strip_miss() -> Result<(), String> {
    let relative_files = vec![(PathBuf::from("Cargo.toml"), b"[workspace]\n".to_vec())];
    // The plain identity accepts whatever spelling it is given (that is
    // its contract for a single live checkout).
    if workspace_file_identity(relative_files.clone()).is_none() {
        return Err("the plain identity must hash relative paths".to_string());
    }
    let portable = workspace_file_identity_portable(relative_files.clone());
    if portable != workspace_file_identity(relative_files) {
        return Err(
            "root-relative collected paths must produce the same portable and plain identities"
                .to_string(),
        );
    }
    // An absolute collected path — the strip-miss shape — must NOT fall
    // back to an absolute-path identity: the whole computation degrades.
    let strip_missed_path = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("target")
        .join("strip-miss")
        .join("Cargo.toml");
    if !strip_missed_path.is_absolute() {
        return Err("the strip-miss fixture must be absolute on this platform".to_string());
    }
    let strip_missed = vec![(strip_missed_path, b"[workspace]\n".to_vec())];
    if workspace_file_identity_portable(strip_missed.clone()).is_some() {
        return Err(
            "a still-absolute collected path must degrade the portable identity to None, not an absolute-path identity"
                .to_string(),
        );
    }
    if workspace_file_identity_portable(strip_missed.clone())
        == workspace_file_identity(strip_missed)
    {
        return Err(
            "a strip miss must not silently reproduce the absolute-path identity".to_string(),
        );
    }
    Ok(())
}

#[test]
fn workspace_portable_identity_ignores_crlf_line_ending_spelling() -> Result<(), String> {
    let canonical = vec![(
        PathBuf::from("Cargo.toml"),
        b"[workspace]\nmembers = [\"crates/app\"]\n# trailing comment\n".to_vec(),
    )];
    let mixed = vec![(
        PathBuf::from("Cargo.toml"),
        b"[workspace]\r\nmembers = [\"crates/app\"]\r\n# trailing comment\r\n".to_vec(),
    )];
    if workspace_file_identity_portable(canonical) == workspace_file_identity_portable(mixed) {
        return Ok(());
    }
    Err("portable workspace identities must ignore CRLF versus LF spelling".to_string())
}

#[test]
fn workspace_portable_identity_does_not_collide_lone_cr_with_lf() -> Result<(), String> {
    let lf = vec![(PathBuf::from("Cargo.toml"), b"[workspace]\n".to_vec())];
    let lone_cr = vec![(PathBuf::from("Cargo.toml"), b"[workspace]\r".to_vec())];
    if workspace_file_identity_portable(lf) != workspace_file_identity_portable(lone_cr) {
        return Ok(());
    }
    Err("portable identities must not collapse standalone CR into LF".to_string())
}

#[test]
fn given_test_file_content_changes_when_cache_key_is_built_then_classified_seam_cache_is_invalidated()
-> Result<(), String> {
    // The cache hashes the same Rust file set fed to `build_index`
    // — production *and* test files. `ClassifiedSeam` carries
    // `TestGripEvidence` derived from test files, so a test-only
    // edit must change the key. This test pins that contract by
    // varying only a test file's content (no test_intent.toml,
    // no suppressions.toml, no production change).
    let prod = PathBuf::from("src/foo.rs");
    let prod_bytes = b"pub fn foo() -> i32 { 1 }\n".to_vec();
    let test_path = PathBuf::from("tests/foo_test.rs");

    let baseline_files = [
        (prod.clone(), prod_bytes.clone()),
        (
            test_path.clone(),
            b"#[test] fn smoke() { assert_eq!(1, 1); }\n".to_vec(),
        ),
    ];
    let baseline = WorkspaceState {
        workspace_root: Path::new("/repo"),
        files: &baseline_files,
        cfg_features: None,
        config_text: None,
        test_intent_text: None,
        suppressions_text: None,
    }
    .cache_key();

    let updated_files = [
        (prod, prod_bytes),
        (
            test_path,
            b"#[test] fn smoke() { assert_eq!(super::foo(), 1); }\n".to_vec(),
        ),
    ];
    let updated = WorkspaceState {
        workspace_root: Path::new("/repo"),
        files: &updated_files,
        cfg_features: None,
        config_text: None,
        test_intent_text: None,
        suppressions_text: None,
    }
    .cache_key();

    if baseline.files_content_hash == updated.files_content_hash {
        return Err(
            "test-only file content change must change files_content_hash so stale \
                 TestGripEvidence cannot survive in the cache"
                .into(),
        );
    }
    if baseline.filename() == updated.filename() {
        return Err("test-only file content change must produce a different cache filename".into());
    }
    Ok(())
}

#[test]
fn given_test_intent_hash_change_when_cache_is_loaded_then_classified_seam_cache_is_invalidated()
-> Result<(), String> {
    let baseline = WorkspaceState {
        test_intent_text: Some(""),
        ..empty_state()
    }
    .cache_key();
    let updated = WorkspaceState {
        test_intent_text: Some("[[test]] name = \"smoke\""),
        ..empty_state()
    }
    .cache_key();
    if baseline.test_intent_hash == updated.test_intent_hash {
        return Err("different test intent must produce different test_intent_hash".into());
    }
    if baseline.filename() == updated.filename() {
        return Err("different test_intent_hash must produce a different cache filename".into());
    }
    Ok(())
}

#[test]
fn given_suppression_hash_change_when_cache_is_loaded_then_classified_seam_cache_is_invalidated()
-> Result<(), String> {
    let baseline = WorkspaceState {
        suppressions_text: Some(""),
        ..empty_state()
    }
    .cache_key();
    let updated = WorkspaceState {
        suppressions_text: Some("[[suppression]] kind = \"exposure_gap\""),
        ..empty_state()
    }
    .cache_key();
    if baseline.suppressions_hash == updated.suppressions_hash {
        return Err("different suppressions text must produce different suppressions_hash".into());
    }
    if baseline.filename() == updated.filename() {
        return Err("different suppressions_hash must produce a different cache filename".into());
    }
    Ok(())
}

#[test]
fn given_oversized_cache_entry_when_loading_then_corrupt_ignored_is_reported() -> Result<(), String>
{
    // Memory bound: a cache file above the encoded shard ceiling is
    // never allocated whole; the load degrades to a rebuild.
    let dir = isolated_dir("oversized");
    ignore_remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).map_err(|err| format!("mkdir: {err}"))?;
    let cache = RepoSeamFactCache::at_dir(dir.clone());
    let key = empty_state().cache_key();
    let path = cache.entry_path(&key);
    let oversized = vec![b'x'; CLASSIFIED_SEAM_CACHE_ENCODED_SHARD_CEILING_BYTES + 1];
    std::fs::write(&path, oversized).map_err(|err| format!("write oversized entry: {err}"))?;
    let result = match cache.load_classified_seams(&key)? {
        CacheLoad::CorruptIgnored { reason } => {
            if reason.contains("exceeds") {
                Ok(())
            } else {
                Err(format!(
                    "oversized reason should name the byte limit, got {reason}"
                ))
            }
        }
        other => Err(format!(
            "expected CorruptIgnored on oversized entry, got {other:?}"
        )),
    };
    ignore_remove_dir_all(&dir);
    result
}

#[test]
fn given_corrupt_cache_entry_when_loading_then_corrupt_ignored_is_reported_without_failing()
-> Result<(), String> {
    let dir = isolated_dir("corrupt");
    ignore_remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).map_err(|err| format!("mkdir: {err}"))?;
    let cache = RepoSeamFactCache::at_dir(dir.clone());
    let key = empty_state().cache_key();
    let path = cache.entry_path(&key);
    std::fs::write(&path, b"{not valid json")
        .map_err(|err| format!("write corrupt entry: {err}"))?;
    let result = match cache.load_classified_seams(&key)? {
        CacheLoad::CorruptIgnored { reason } => {
            if !reason.contains("decode failed") {
                Err(format!(
                    "corrupt reason should explain decode failure, got {reason}"
                ))
            } else {
                Ok(())
            }
        }
        other => Err(format!(
            "expected CorruptIgnored on bad json, got {other:?}"
        )),
    };
    ignore_remove_dir_all(&dir);
    result
}

#[test]
fn given_envelope_key_mismatch_when_loading_then_miss_is_returned_without_failing()
-> Result<(), String> {
    let dir = isolated_dir("keymismatch");
    ignore_remove_dir_all(&dir);
    let cache = RepoSeamFactCache::at_dir(dir.clone());
    let key_a = WorkspaceState {
        cfg_features: Some("a"),
        ..empty_state()
    }
    .cache_key();
    let key_b = WorkspaceState {
        cfg_features: Some("b"),
        ..empty_state()
    }
    .cache_key();
    cache
        .store_classified_seams_with_limit(
            &key_a,
            &[sample_classified()],
            None,
            CLASSIFIED_SEAM_CACHE_STORE_LIMIT,
        )
        .map_err(|err| format!("store under key_a: {err}"))?;
    // Write key_a's envelope under key_b's filename — simulates a
    // hash collision or stale entry.
    let envelope = CacheEnvelope::new(key_a.clone(), vec![sample_classified()], None);
    std::fs::create_dir_all(&dir).map_err(|err| format!("mkdir: {err}"))?;
    let bytes = codec::encode(&envelope)?;
    std::fs::write(cache.entry_path(&key_b), bytes)
        .map_err(|err| format!("write under wrong filename: {err}"))?;
    let result = match cache.load_classified_seams(&key_b)? {
        CacheLoad::Miss => Ok(()),
        other => Err(format!(
            "expected Miss when envelope key mismatches request, got {other:?}"
        )),
    };
    ignore_remove_dir_all(&dir);
    result
}

#[test]
fn given_file_facts_cached_when_loading_same_file_bytes_then_hit_is_returned() -> Result<(), String>
{
    let dir = isolated_dir("file-facts-warm");
    ignore_remove_dir_all(&dir);
    let cache = RepoFileFactCache::at_dir(dir.clone());
    let path = PathBuf::from("src/lib.rs");
    let key = RepoFileFactCacheKey::new(&path, b"pub fn cached() {}\n");
    let facts = FileFacts {
        path: path.clone(),
        source: "pub fn cached() {}\n".into(),
        ..FileFacts::default()
    };

    cache
        .store_file_facts(&key, &facts)
        .map_err(|err| format!("store file facts should succeed: {err}"))?;

    let result = match cache.load_file_facts(&key) {
        CacheLoad::Hit(loaded) => {
            if loaded != facts {
                Err("loaded file facts should match stored facts".to_string())
            } else {
                Ok(())
            }
        }
        other => Err(format!("expected file fact cache hit, got {other:?}")),
    };
    ignore_remove_dir_all(&dir);
    result
}

#[test]
fn given_file_content_changes_when_file_facts_load_then_miss_is_returned() -> Result<(), String> {
    let dir = isolated_dir("file-facts-invalidates");
    ignore_remove_dir_all(&dir);
    let cache = RepoFileFactCache::at_dir(dir.clone());
    let path = PathBuf::from("src/lib.rs");
    let original_key = RepoFileFactCacheKey::new(&path, b"pub fn cached() -> i32 { 1 }\n");
    let changed_key = RepoFileFactCacheKey::new(&path, b"pub fn cached() -> i32 { 2 }\n");
    let facts = FileFacts {
        path: path.clone(),
        source: "pub fn cached() -> i32 { 1 }\n".into(),
        ..FileFacts::default()
    };

    cache
        .store_file_facts(&original_key, &facts)
        .map_err(|err| format!("store original file facts: {err}"))?;
    if !cache.known_file_paths().contains(&path) {
        return Err("changed content should identify a prior same-path version".to_string());
    }

    let result = match cache.load_file_facts(&changed_key) {
        CacheLoad::Miss => Ok(()),
        other => Err(format!(
            "expected Miss after file content change, got {other:?}"
        )),
    };
    ignore_remove_dir_all(&dir);
    result
}

// #4918: on Windows, a read routed through a file component decodes as
// `NotFound` — the same kind as an absent entry — so a cache base that
// is a regular file silenced the once-per-build warning entirely. These
// tests pin the positive base probe without depending on errno mapping,
// so they pass identically on every platform.
#[test]
fn given_cache_base_is_a_regular_file_when_loading_file_facts_then_reason_names_the_condition()
-> Result<(), String> {
    let dir = isolated_dir("file-facts-base-is-file");
    ignore_remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).map_err(|err| format!("fixture setup failed: {err}"))?;
    let base = dir.join("cache-is-a-file");
    std::fs::write(&base, "not a directory\n")
        .map_err(|err| format!("fixture setup failed: {err}"))?;
    let cache = RepoFileFactCache::at_dir(base.clone());
    let key = RepoFileFactCacheKey::new(Path::new("src/lib.rs"), b"fn main() {}");

    let result = match cache.load_file_facts(&key) {
        CacheLoad::CorruptIgnored { reason } => {
            let expected = format!("cache dir is not a directory: {}", base.display());
            if reason == expected {
                Ok(())
            } else {
                Err(format!("unexpected unusable-base reason: {reason}"))
            }
        }
        other => Err(format!(
            "expected CorruptIgnored for a regular-file cache base, got {other:?}"
        )),
    };
    ignore_remove_dir_all(&dir);
    result
}

#[test]
fn given_missing_cache_base_when_loading_file_facts_then_stays_silent_miss() -> Result<(), String> {
    // The discriminator must fire only for an existing non-directory
    // base: the ordinary missing-directory case keeps the silent-Miss
    // behavior and must not feed the cache warning.
    let base = isolated_dir("file-facts-base-absent");
    ignore_remove_dir_all(&base);
    let cache = RepoFileFactCache::at_dir(base);
    let key = RepoFileFactCacheKey::new(Path::new("src/lib.rs"), b"fn main() {}");

    match cache.load_file_facts(&key) {
        CacheLoad::Miss => Ok(()),
        other => Err(format!(
            "expected silent Miss on an absent cache base, got {other:?}"
        )),
    }
}

#[test]
fn file_fact_cache_stats_status_label_is_trace_safe() {
    let stats = FileFactCacheStats {
        hits: 2,
        misses: 3,
        corrupt_ignored: 1,
        stores: 3,
        store_errors: 0,
        invalidated_files: BTreeSet::new(),
        store_failures: Vec::new(),
        store_failures_dropped: 0,
    };
    assert_eq!(
        stats.status_label(),
        "hits_2_misses_3_corrupt_1_store_errors_0"
    );
}

#[test]
fn store_failure_row_names_path_stage_and_error() -> Result<(), String> {
    // Deterministic cross-platform store failure: the cache dir sits
    // under a regular file, so directory creation cannot succeed.
    let dir = isolated_dir("store-failure-row");
    ignore_remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).map_err(|err| format!("fixture setup failed: {err}"))?;
    let blocker = dir.join("blocker");
    std::fs::write(&blocker, b"not a directory")
        .map_err(|err| format!("fixture setup failed: {err}"))?;
    let cache = RepoFileFactCache::at_dir(blocker.join("entries"));
    let key = RepoFileFactCacheKey::new(Path::new("src/lib.rs"), b"fn main() {}");
    let error = match cache.store_file_facts(&key, &FileFacts::default()) {
        Ok(()) => return Err("store under a file path should fail".to_string()),
        Err(error) => error,
    };
    assert_eq!(
        error.stage,
        FileFactStoreStage::CreateDir,
        "dir creation is the failing stage: {error:?}"
    );
    assert!(
        error
            .message
            .starts_with("create file fact cache dir failed:"),
        "unexpected error vocabulary: {error:?}"
    );
    let mut stats = FileFactCacheStats::default();
    stats.record_store_failure(PathBuf::from("src/lib.rs"), error);
    assert_eq!(stats.store_errors, 1);
    assert_eq!(stats.store_failures.len(), 1);
    let row = &stats.store_failures[0];
    assert_eq!(row.path, PathBuf::from("src/lib.rs"));
    assert_eq!(row.stage, "create_dir");
    assert!(
        row.error.starts_with("create file fact cache dir failed:"),
        "row must carry the error text: {row:?}"
    );
    assert!(stats.status_label().ends_with("store_errors_1"));
    ignore_remove_dir_all(&dir);
    Ok(())
}

/// #9633 (audit F-C4-4): a file where the entry directory should be is a
/// missing entry for the read, not corrupt data; the failed write is the
/// one reported store failure.
#[test]
fn read_through_file_component_is_miss_and_write_is_the_store_failure() -> Result<(), String> {
    let dir = isolated_dir("read-through-file");
    ignore_remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).map_err(|err| format!("fixture setup failed: {err}"))?;
    let blocker = dir.join("blocker");
    std::fs::write(&blocker, b"not a directory")
        .map_err(|err| format!("fixture setup failed: {err}"))?;
    let cache = RepoFileFactCache::at_dir(blocker.join("entries"));
    let key = RepoFileFactCacheKey::new(Path::new("src/lib.rs"), b"fn main() {}");
    match cache.load_file_facts(&key) {
        CacheLoad::Miss => {}
        CacheLoad::CorruptIgnored { reason } => {
            return Err(format!("read through a file counted as corrupt: {reason}"));
        }
        CacheLoad::Hit(_) => return Err("unexpected hit".to_string()),
    }
    let error = match cache.store_file_facts(&key, &FileFacts::default()) {
        Ok(()) => return Err("store under a file path should fail".to_string()),
        Err(error) => error,
    };
    assert_eq!(error.stage, FileFactStoreStage::CreateDir);
    ignore_remove_dir_all(&dir);
    Ok(())
}

#[test]
fn store_failure_rows_bound_overflow_with_count() {
    let mut stats = FileFactCacheStats::default();
    for index in 0..(MAX_STORE_FAILURE_ROWS + 5) {
        stats.record_store_failure(
            PathBuf::from(format!("src/file{index}.rs")),
            FileFactStoreError {
                stage: FileFactStoreStage::Write,
                message: format!("write failure {index}"),
            },
        );
    }
    assert_eq!(stats.store_errors, MAX_STORE_FAILURE_ROWS + 5);
    assert_eq!(stats.store_failures.len(), MAX_STORE_FAILURE_ROWS);
    assert_eq!(stats.store_failures_dropped, 5);
    assert_eq!(
        stats.store_failures[0].path,
        PathBuf::from("src/file0.rs"),
        "retained rows stay in encounter order"
    );
}

#[test]
fn store_stage_labels_are_stable() {
    assert_eq!(FileFactStoreStage::CreateDir.as_str(), "create_dir");
    assert_eq!(FileFactStoreStage::Encode.as_str(), "encode");
    assert_eq!(FileFactStoreStage::Write.as_str(), "write");
    assert_eq!(
        FileFactStoreStage::ClassifiedSeamStore.as_str(),
        "classified_seam_store"
    );
    assert_eq!(
        FileFactStoreStage::CorpusFingerprintStore.as_str(),
        "corpus_fingerprint_store"
    );
}

#[test]
fn store_error_renders_as_bare_message_for_legacy_callers() {
    let error = FileFactStoreError {
        stage: FileFactStoreStage::Encode,
        message: "encode file facts failed: boom".to_string(),
    };
    assert_eq!(error.to_string(), "encode file facts failed: boom");
    let rendered: String = error.into();
    assert_eq!(rendered, "encode file facts failed: boom");
}

#[test]
fn cache_base_dir_returns_default_when_env_is_unset() {
    let root = PathBuf::from("/some/workspace");
    let result = cache_base_dir_from_env(&root, Err(std::env::VarError::NotPresent));
    assert_eq!(
        result,
        root.join("target").join("ripr").join("cache"),
        "unset env must return default cache base"
    );
}

#[test]
fn cache_base_dir_returns_default_when_env_is_empty() {
    let root = PathBuf::from("/some/workspace");
    let result = cache_base_dir_from_env(&root, Ok(String::new()));
    assert_eq!(
        result,
        root.join("target").join("ripr").join("cache"),
        "empty RIPR_CACHE_DIR must return default cache base"
    );
}

#[test]
fn cache_base_dir_returns_env_value_when_set() {
    let root = PathBuf::from("/some/workspace");
    let override_dir = "/tmp/my-ripr-cache";
    let result = cache_base_dir_from_env(&root, Ok(override_dir.to_string()));
    assert_eq!(
        result,
        PathBuf::from(override_dir),
        "non-empty RIPR_CACHE_DIR must override the default cache base"
    );
}

#[test]
fn cache_base_dir_trims_whitespace_from_env_value() {
    let root = PathBuf::from("/some/workspace");
    let result = cache_base_dir_from_env(&root, Ok("  /tmp/trimmed-cache  ".to_string()));
    assert_eq!(
        result,
        PathBuf::from("/tmp/trimmed-cache"),
        "RIPR_CACHE_DIR value must be trimmed before use"
    );
}

/// Tiny non-crypto unique-ish suffix for tempdir naming. Avoids
/// depending on `tempfile` and avoids tests racing each other when
/// run with `--test-threads`.
fn uuid_like() -> String {
    use std::time::{SystemTime, UNIX_EPOCH};
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    format!("{}-{:x}", std::process::id(), nanos)
}

// ---- module-tree scan bundle (#9794) ----------------------------------

fn sample_module_tree_scans() -> BTreeMap<String, RustModuleTreeScan> {
    let text = "mod a;\n";
    let scan = crate::analysis::syntax::rust_module_tree_scan(text);
    BTreeMap::from([(module_tree_scan_key(text), scan)])
}

#[test]
fn module_tree_scan_bundle_round_trips_and_keys_by_exact_content() -> Result<(), String> {
    let dir = isolated_dir("module-tree-scans-round-trip");
    ignore_remove_dir_all(&dir);
    let cache = RepoModuleTreeScanCache::at_dir(dir.clone());
    assert!(cache.load().is_empty(), "a cold bundle reads as empty");
    let scans = sample_module_tree_scans();
    cache.store(&scans)?;
    assert_eq!(cache.load(), scans);
    let stored = module_tree_scan_key("mod a;\n");
    assert!(cache.load().contains_key(&stored));
    assert!(!cache.load().contains_key(&module_tree_scan_key("mod b;\n")));
    assert_ne!(
        module_tree_scan_key("mod a;\n"),
        module_tree_scan_key("mod a;\n\n"),
        "length is part of the key"
    );
    ignore_remove_dir_all(&dir);
    Ok(())
}

#[test]
fn module_tree_scan_bundle_that_fails_its_digest_or_build_reads_as_empty() -> Result<(), String> {
    let dir = isolated_dir("module-tree-scans-tampered");
    ignore_remove_dir_all(&dir);
    let cache = RepoModuleTreeScanCache::at_dir(dir.clone());
    cache.store(&sample_module_tree_scans())?;
    let path = cache.entry_path();
    let original = std::fs::read_to_string(&path).map_err(|error| error.to_string())?;

    let edited = original.replace("\"name\":\"a\"", "\"name\":\"forged\"");
    assert_ne!(edited, original, "control: the edit applied");
    std::fs::write(&path, &edited).map_err(|error| error.to_string())?;
    assert!(cache.load().is_empty(), "edited body fails its digest");

    let other_build = original.replace(crate::build_identity::cache_identity(), "some-other-build");
    assert_ne!(other_build, original, "control: the identity applied");
    std::fs::write(&path, other_build).map_err(|error| error.to_string())?;
    assert!(
        cache.load().is_empty(),
        "another build's bundle is not served"
    );

    std::fs::write(&path, b"{not json").map_err(|error| error.to_string())?;
    assert!(cache.load().is_empty(), "undecodable bundle reads as empty");
    ignore_remove_dir_all(&dir);
    Ok(())
}

#[test]
fn module_tree_scan_bundle_above_the_byte_ceiling_reads_as_empty() -> Result<(), String> {
    // Memory bound: a bundle file above the load ceiling is never
    // allocated whole; the load degrades to a cold rebuild. Trailing
    // spaces keep the oversized file decodable, so only the byte
    // ceiling can explain an empty read.
    let dir = isolated_dir("module-tree-scans-oversized");
    ignore_remove_dir_all(&dir);
    let cache = RepoModuleTreeScanCache::at_dir(dir.clone());
    let scans = sample_module_tree_scans();
    cache.store(&scans)?;
    assert_eq!(cache.load(), scans, "control: the stored bundle loads");

    let path = cache.entry_path();
    let mut bytes = std::fs::read(&path).map_err(|error| error.to_string())?;
    let ceiling = module_tree_scan_cache_max_bytes()
        .map_err(|error| format!("ceiling must resolve: {error}"))?;
    if bytes.len() > ceiling {
        return Err("control: stored bundle already exceeds the ceiling".to_string());
    }
    bytes.resize(ceiling + 1, b' ');
    std::fs::write(&path, &bytes).map_err(|error| error.to_string())?;
    assert!(
        cache.load().is_empty(),
        "a bundle above the byte ceiling reads as empty, not allocated whole"
    );
    ignore_remove_dir_all(&dir);
    Ok(())
}

// ---- cache envelope + limit_info round-trip tests (Slice B) -----------

#[test]
fn cache_envelope_with_limit_info_round_trips() -> Result<(), String> {
    let dir = isolated_dir("envelope-limit-info");
    ignore_remove_dir_all(&dir);
    let cache = RepoSeamFactCache::at_dir(dir.clone());
    let key = empty_state().cache_key();
    let seams = vec![sample_classified()];
    let limit_info = CachedSeamLimitInfo {
        analyzed: 1,
        total: 5,
        source: SeamLimitSource::Configured,
    };
    cache
        .store_classified_seams_with_limit(
            &key,
            &seams,
            Some(&limit_info),
            CLASSIFIED_SEAM_CACHE_STORE_LIMIT,
        )
        .map_err(|err| format!("store with limit_info should succeed: {err}"))?;

    let result = match cache.load_classified_seams(&key)? {
        CacheLoad::Hit((loaded, loaded_limit)) => {
            if loaded.len() != seams.len() {
                Err(format!(
                    "seam count mismatch: {} vs {}",
                    loaded.len(),
                    seams.len()
                ))
            } else {
                match loaded_limit {
                    None => Err("expected Some(limit_info) on hit, got None".to_string()),
                    Some(li) => {
                        if li.analyzed != limit_info.analyzed {
                            Err(format!(
                                "analyzed mismatch: {} vs {}",
                                li.analyzed, limit_info.analyzed
                            ))
                        } else if li.total != limit_info.total {
                            Err(format!(
                                "total mismatch: {} vs {}",
                                li.total, limit_info.total
                            ))
                        } else if li.source.as_str() != limit_info.source.as_str() {
                            Err(format!(
                                "source mismatch: {} vs {}",
                                li.source.as_str(),
                                limit_info.source.as_str()
                            ))
                        } else {
                            Ok(())
                        }
                    }
                }
            }
        }
        other => Err(format!("expected Hit with limit_info, got {other:?}")),
    };
    ignore_remove_dir_all(&dir);
    result
}

#[test]
fn cache_envelope_missing_limit_info_field_deserializes_as_none() -> Result<(), String> {
    // Simulate a pre-Slice-B cache file (no `seam_limit_info` field):
    // it should deserialize cleanly with seam_limit_info = None.
    let dir = isolated_dir("envelope-compat");
    ignore_remove_dir_all(&dir);
    let cache = RepoSeamFactCache::at_dir(dir.clone());
    let key = empty_state().cache_key();
    let seams = vec![sample_classified()];

    // Store normally (no limit_info → None).
    cache
        .store_classified_seams_with_limit(&key, &seams, None, CLASSIFIED_SEAM_CACHE_STORE_LIMIT)
        .map_err(|err| format!("store: {err}"))?;

    // Load the raw JSON and strip out the seam_limit_info key to simulate
    // an old cache entry that never had the field.
    let entry_path = cache.entry_path(&key);
    let raw = std::fs::read(&entry_path).map_err(|err| format!("read entry: {err}"))?;
    let mut json_val: serde_json::Value =
        serde_json::from_slice(&raw).map_err(|err| format!("parse entry: {err}"))?;
    json_val
        .as_object_mut()
        .map(|m| m.remove("seam_limit_info"));
    let rewritten = serde_json::to_vec(&json_val).map_err(|err| format!("re-encode: {err}"))?;
    std::fs::write(&entry_path, rewritten).map_err(|err| format!("rewrite: {err}"))?;

    let result = match cache.load_classified_seams(&key)? {
        CacheLoad::Hit((_, limit_info)) => {
            if limit_info.is_some() {
                Err(format!(
                    "old cache entry without seam_limit_info should deserialize as None, got {limit_info:?}"
                ))
            } else {
                Ok(())
            }
        }
        other => Err(format!("expected Hit on compat cache entry, got {other:?}")),
    };
    ignore_remove_dir_all(&dir);
    result
}

#[test]
fn complete_run_stores_none_limit_info_in_envelope() -> Result<(), String> {
    let dir = isolated_dir("envelope-complete");
    ignore_remove_dir_all(&dir);
    let cache = RepoSeamFactCache::at_dir(dir.clone());
    let key = empty_state().cache_key();
    let seams = vec![sample_classified()];

    cache
        .store_classified_seams_with_limit(&key, &seams, None, CLASSIFIED_SEAM_CACHE_STORE_LIMIT)
        .map_err(|err| format!("store complete: {err}"))?;

    let result = match cache.load_classified_seams(&key)? {
        CacheLoad::Hit((_, None)) => Ok(()),
        CacheLoad::Hit((_, Some(info))) => Err(format!(
            "complete run should return None limit_info, got analyzed={} total={}",
            info.analyzed, info.total
        )),
        other => Err(format!("expected Hit on complete cache, got {other:?}")),
    };
    ignore_remove_dir_all(&dir);
    result
}

// ---- corpus fingerprint cache tests (issue #2108) -------------------

fn write_corpus_file(root: &Path, relative: &str, content: &str) -> Result<PathBuf, String> {
    let path = root.join(relative);
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent).map_err(|err| format!("mkdir: {err}"))?;
    }
    std::fs::write(&path, content).map_err(|err| format!("write {relative}: {err}"))?;
    Ok(PathBuf::from(relative))
}

#[cfg(unix)]
fn recorded_stat_witness() -> StatWitness {
    StatWitness {
        modified: std::time::Duration::new(1_700_000_000, 123),
        len: 38,
        ctime: 1_700_000_001,
        ctime_nsec: 456,
        device: 7,
        inode: 11,
    }
}

#[cfg(unix)]
fn assert_recorded_stat_identity_misses_cache(
    label: &str,
    replacement: StatWitness,
) -> Result<(), String> {
    let before = recorded_stat_witness();
    let path = Path::new("src/lib.rs");
    assert_eq!(
        before.entry(path),
        concat!(
            "src/lib.rs\0",
            "1700000000\0",
            "123\0",
            "38\0",
            "1700000001\0",
            "456\0",
            "7\0",
            "11"
        ),
        "the schema 0.4 tuple encoding must remain byte-identical"
    );
    assert_eq!(
        (before.modified, before.len, before.ctime, before.ctime_nsec),
        (
            replacement.modified,
            replacement.len,
            replacement.ctime,
            replacement.ctime_nsec
        ),
        "recorded replacement must preserve every legacy stat field"
    );
    let original = hash_stat_entries(vec![before.entry(path)]);
    let replaced = hash_stat_entries(vec![replacement.entry(path)]);
    let dir = isolated_dir(label);
    ignore_remove_dir_all(&dir);
    let cache = RepoCorpusFingerprintCache::at_dir(dir.join("cache"));
    cache.store(&dir, &original, "original-content-hash")?;
    assert_eq!(
        cache.lookup(&dir, &original).as_deref(),
        Some("original-content-hash"),
        "the real cache producer must first admit the original mapping"
    );
    assert_eq!(
        cache.lookup(&dir, &replaced),
        None,
        "replacement identity must not select the prior content hash"
    );
    assert_ne!(original, replaced);
    ignore_remove_dir_all(&dir);
    Ok(())
}

#[cfg(unix)]
#[test]
fn stat_identity_recorded_device_change_misses_prior_cache() -> Result<(), String> {
    assert_recorded_stat_identity_misses_cache(
        "fingerprint-recorded-device",
        StatWitness {
            device: 8,
            ..recorded_stat_witness()
        },
    )
}

#[cfg(unix)]
#[test]
fn stat_identity_recorded_inode_change_misses_prior_cache() -> Result<(), String> {
    assert_recorded_stat_identity_misses_cache(
        "fingerprint-recorded-inode",
        StatWitness {
            inode: 12,
            ..recorded_stat_witness()
        },
    )
}

#[cfg(unix)]
#[test]
fn stat_identity_live_extraction_and_corpus_route_match_raw_metadata() -> Result<(), String> {
    use std::os::unix::fs::MetadataExt;

    let dir = isolated_dir("fingerprint-raw-stat-route");
    ignore_remove_dir_all(&dir);
    let files = [
        write_corpus_file(&dir, "src/b.rs", "pub fn b() {}\n")?,
        write_corpus_file(&dir, "src/a.rs", "pub fn a() {}\n")?,
    ];
    let mut raw_entries = Vec::new();
    let mut identities = Vec::new();
    for path in &files {
        let metadata = std::fs::metadata(dir.join(path)).map_err(|err| err.to_string())?;
        let extracted = StatWitness::from_metadata(&metadata).ok_or("extract stat witness")?;
        let identity = (metadata.dev(), metadata.ino());
        assert_eq!((extracted.device, extracted.inode), identity);
        identities.push(identity);
        // Independent expectation: do not use StatWitness extraction,
        // entry encoding or hash_stat_entries to construct these bytes.
        let modified = metadata
            .modified()
            .map_err(|err| err.to_string())?
            .duration_since(std::time::UNIX_EPOCH)
            .map_err(|err| err.to_string())?;
        raw_entries.push(format!(
            "{}\0{}\0{}\0{}\0{}\0{}\0{}\0{}\n",
            path.to_string_lossy().replace('\\', "/"),
            modified.as_secs(),
            modified.subsec_nanos(),
            metadata.len(),
            metadata.ctime(),
            metadata.ctime_nsec(),
            metadata.dev(),
            metadata.ino()
        ));
    }
    assert_ne!(
        identities[0], identities[1],
        "two real files must have distinct identities"
    );
    raw_entries.sort();
    assert_eq!(
        corpus_fingerprint(&dir, &files),
        Some(hash_str(&raw_entries.concat())),
        "the production corpus route must consume the raw stat tuple"
    );
    ignore_remove_dir_all(&dir);
    Ok(())
}

/// Rewrite `path` with identical content until the inode change time
/// advances, so subsequent ctime assertions hold on filesystems with
/// coarse timestamp granularity (~1ms is common; some fuse/overlay or
/// FAT-like filesystems are coarser). Bounded so a filesystem that
/// never bumps ctime fails the test loudly instead of hanging.
#[cfg(unix)]
fn wait_for_ctime_tick(path: &Path) -> Result<(), String> {
    use std::os::unix::fs::MetadataExt;
    let reference = std::fs::metadata(path)
        .map(|m| (m.ctime(), m.ctime_nsec()))
        .map_err(|err| format!("stat ctime: {err}"))?;
    let content = std::fs::read(path).map_err(|err| format!("read for tick: {err}"))?;
    for _ in 0..1_000 {
        std::fs::write(path, &content).map_err(|err| format!("tick rewrite: {err}"))?;
        let current = std::fs::metadata(path)
            .map(|m| (m.ctime(), m.ctime_nsec()))
            .map_err(|err| format!("stat ctime: {err}"))?;
        if current != reference {
            return Ok(());
        }
        std::thread::sleep(std::time::Duration::from_millis(2));
    }
    Err("filesystem ctime never advanced; ctime assertions cannot run here".to_string())
}

#[test]
fn corpus_fingerprint_is_stable_for_unchanged_files() -> Result<(), String> {
    let dir = isolated_dir("fingerprint-stable");
    ignore_remove_dir_all(&dir);
    let a = write_corpus_file(&dir, "src/a.rs", "pub fn a() -> i32 { 1 }\n")?;
    let b = write_corpus_file(&dir, "src/b.rs", "pub fn b() -> i32 { 2 }\n")?;

    let first = corpus_fingerprint(&dir, &[a.clone(), b.clone()]);
    let second = corpus_fingerprint(&dir, &[b, a]);
    assert_eq!(
        first, second,
        "fingerprint must not depend on discovery order"
    );
    #[cfg(unix)]
    assert!(
        first.is_some(),
        "unix carries the ctime content-change witness, so a stat-able corpus must sign"
    );
    #[cfg(not(unix))]
    assert!(
        first.is_none(),
        "#3848: with no content-change witness no signature may be produced at all"
    );

    ignore_remove_dir_all(&dir);
    Ok(())
}

/// Signature drift is only a subject where a signature is produced at
/// all. Non-unix platforms are covered by
/// `corpus_fingerprint_is_none_without_a_content_change_witness`,
/// which asserts the stronger property that no signature exists there
/// (issue #3848).
#[cfg(unix)]
#[test]
fn corpus_fingerprint_changes_with_size_or_mtime_or_path_set() -> Result<(), String> {
    let dir = isolated_dir("fingerprint-drift");
    ignore_remove_dir_all(&dir);
    let a = write_corpus_file(&dir, "src/a.rs", "pub fn a() -> i32 { 1 }\n")?;
    let baseline = corpus_fingerprint(&dir, std::slice::from_ref(&a))
        .ok_or("baseline fingerprint should compute")?;

    // Size change (mtime preserved via set_modified): must invalidate.
    let original_mtime = std::fs::metadata(dir.join(&a))
        .and_then(|m| m.modified())
        .map_err(|err| format!("stat mtime: {err}"))?;
    std::fs::write(dir.join(&a), "pub fn a() -> i32 { 12345 }\n// padding\n")
        .map_err(|err| format!("rewrite: {err}"))?;
    let file = std::fs::File::options()
        .write(true)
        .open(dir.join(&a))
        .map_err(|err| format!("open for set_modified: {err}"))?;
    file.set_modified(original_mtime)
        .map_err(|err| format!("set_modified: {err}"))?;
    let size_changed = corpus_fingerprint(&dir, std::slice::from_ref(&a))
        .ok_or("size-changed fingerprint should compute")?;
    assert_ne!(
        baseline, size_changed,
        "size change with preserved mtime must change the fingerprint"
    );

    // Same size, bumped mtime: must invalidate. The ctime tick wait
    // first guarantees the unix ctime has advanced even on filesystems
    // with coarse timestamp granularity, so the unix assertion below
    // is deterministic.
    #[cfg(unix)]
    wait_for_ctime_tick(&dir.join(&a))?;
    std::fs::write(dir.join(&a), "pub fn a() -> i32 { 1 }\n")
        .map_err(|err| format!("restore: {err}"))?;
    let restored = corpus_fingerprint(&dir, std::slice::from_ref(&a))
        .ok_or("restored fingerprint should compute")?;
    assert_ne!(
        size_changed, restored,
        "restoring the original content changes the size back"
    );
    let file = std::fs::File::options()
        .write(true)
        .open(dir.join(&a))
        .map_err(|err| format!("open for set_modified: {err}"))?;
    file.set_modified(original_mtime)
        .map_err(|err| format!("set_modified: {err}"))?;
    let restored_signature = corpus_fingerprint(&dir, std::slice::from_ref(&a))
        .ok_or("restored-signature fingerprint should compute")?;
    assert_ne!(
        baseline, restored_signature,
        "unix: the rewrites above bumped ctime, so restoring content + mtime must NOT reproduce the baseline fingerprint"
    );

    // Path-set change: must invalidate.
    let b = write_corpus_file(&dir, "src/b.rs", "pub fn b() -> i32 { 2 }\n")?;
    let with_b =
        corpus_fingerprint(&dir, &[a.clone(), b]).ok_or("two-file fingerprint should compute")?;
    assert_ne!(
        baseline, with_b,
        "adding a file must change the fingerprint"
    );

    ignore_remove_dir_all(&dir);
    Ok(())
}

/// Unix hardening (codex P2 on #2175): a same-size content rewrite
/// with the mtime explicitly restored — exactly what `rsync -a`,
/// `cp --preserve=timestamps`, or an archive extractor does — bumps
/// the inode change time, so the fingerprint must change.
#[cfg(unix)]
#[test]
fn corpus_fingerprint_unix_ctime_invalidates_mtime_preserving_rewrite() -> Result<(), String> {
    let dir = isolated_dir("fingerprint-ctime");
    ignore_remove_dir_all(&dir);
    let a = write_corpus_file(&dir, "src/a.rs", "pub fn a() -> i32 { 1 }\n")?;
    let baseline = corpus_fingerprint(&dir, std::slice::from_ref(&a))
        .ok_or("baseline fingerprint should compute")?;

    let original_mtime = std::fs::metadata(dir.join(&a))
        .and_then(|m| m.modified())
        .map_err(|err| format!("stat mtime: {err}"))?;
    // Guarantee at least one filesystem timestamp tick has elapsed so
    // the rewrite below bumps ctime even on coarse-granularity
    // filesystems; the helper rewrites identical bytes, so only the
    // signature — never the content — is affected.
    wait_for_ctime_tick(&dir.join(&a))?;
    // Same length, different bytes — mtime and size preserved.
    std::fs::write(dir.join(&a), "pub fn a() -> i32 { 2 }\n")
        .map_err(|err| format!("rewrite: {err}"))?;
    let file = std::fs::File::options()
        .write(true)
        .open(dir.join(&a))
        .map_err(|err| format!("open for set_modified: {err}"))?;
    file.set_modified(original_mtime)
        .map_err(|err| format!("set_modified: {err}"))?;

    let after = corpus_fingerprint(&dir, std::slice::from_ref(&a))
        .ok_or("post-rewrite fingerprint should compute")?;
    assert_ne!(
        baseline, after,
        "unix ctime must invalidate the fingerprint on a same-size rewrite with restored mtime"
    );

    ignore_remove_dir_all(&dir);
    Ok(())
}

/// Issue #3848: on a platform with no content-change witness the
/// aggregate stat shortcut is refused outright, so the exact edit that
/// defeated it — same byte length, modification time restored — cannot
/// reproduce a signature, because no signature is produced at all.
/// Nothing can then be looked up from or stored into the mapping.
///
/// This is the platform-side regression lock. It executes only on the
/// affected platform (native Windows CI); a Linux pass proves nothing
/// about it and must not be reported as covering this case.
#[cfg(not(unix))]
#[test]
fn corpus_fingerprint_is_none_without_a_content_change_witness() -> Result<(), String> {
    let dir = isolated_dir("fingerprint-no-witness");
    ignore_remove_dir_all(&dir);
    let a = write_corpus_file(&dir, "src/a.rs", "pub fn a() -> i32 { 1 }\n")?;

    // The corpus is ordinary and fully stat-able: every `None` below is
    // the platform rule, not a stat failure.
    let metadata = std::fs::metadata(dir.join(&a)).map_err(|err| format!("stat: {err}"))?;
    let original_mtime = metadata
        .modified()
        .map_err(|err| format!("stat mtime: {err}"))?;
    let original_len = metadata.len();
    assert_eq!(
        corpus_fingerprint(&dir, std::slice::from_ref(&a)),
        None,
        "no content-change witness: a stat-able corpus must still refuse to sign"
    );

    // Same length, different bytes, modification time restored.
    std::fs::write(dir.join(&a), "pub fn a() -> i32 { 2 }\n")
        .map_err(|err| format!("rewrite: {err}"))?;
    let file = std::fs::File::options()
        .write(true)
        .open(dir.join(&a))
        .map_err(|err| format!("open for set_modified: {err}"))?;
    file.set_modified(original_mtime)
        .map_err(|err| format!("set_modified: {err}"))?;
    drop(file);

    // Assert the observed filesystem state really is the trap case
    // rather than assuming `set_modified` took effect.
    let after = std::fs::metadata(dir.join(&a)).map_err(|err| format!("re-stat: {err}"))?;
    assert_eq!(
        after.len(),
        original_len,
        "the edit must preserve length for this to be the stale-reuse case"
    );
    assert_eq!(
        after
            .modified()
            .map_err(|err| format!("re-stat mtime: {err}"))?,
        original_mtime,
        "the edit must restore mtime for this to be the stale-reuse case"
    );

    assert_eq!(
        corpus_fingerprint(&dir, std::slice::from_ref(&a)),
        None,
        "#3848: the same-length mtime-restoring edit must not reproduce a reusable signature"
    );

    ignore_remove_dir_all(&dir);
    Ok(())
}

#[test]
fn corpus_fingerprint_lookup_detailed_names_the_miss_kind() -> Result<(), String> {
    // Issue #3859: the warm no-impact fast path needs more than
    // hit/miss — a cold cache, a corrupt entry, and an incompatible
    // entry each trace a different fallback reason. Fabricated
    // fingerprints keep this platform-independent.
    let dir = isolated_dir("fingerprint-lookup-kind");
    ignore_remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).map_err(|err| format!("mkdir: {err}"))?;
    let cache = RepoCorpusFingerprintCache::at_dir(dir.join("cache"));
    let fingerprint = "0123456789abcdef";
    assert_eq!(
        cache.lookup_detailed(&dir, fingerprint),
        CorpusFingerprintLookup::Missing,
        "absent entry must report Missing"
    );
    cache
        .store(&dir, fingerprint, "hash-of-contents")
        .map_err(|err| format!("store: {err}"))?;
    assert_eq!(
        cache.lookup_detailed(&dir, fingerprint),
        CorpusFingerprintLookup::Hit("hash-of-contents".to_owned()),
        "compatible entry must report Hit"
    );
    assert_eq!(
        cache.lookup(&dir, fingerprint),
        Some("hash-of-contents".to_owned()),
        "lookup must keep delegating Hit to Some"
    );
    assert_eq!(
        cache.lookup(&dir, "other-fingerprint"),
        None,
        "lookup must keep degrading every non-hit to None"
    );
    ignore_remove_dir_all(&dir);
    Ok(())
}

#[test]
fn corpus_fingerprint_lookup_detailed_rejects_undecodable_entry() -> Result<(), String> {
    let dir = isolated_dir("fingerprint-lookup-corrupt");
    ignore_remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).map_err(|err| format!("mkdir: {err}"))?;
    let cache = RepoCorpusFingerprintCache::at_dir(dir.join("cache"));
    let fingerprint = "0123456789abcdef";
    cache
        .store(&dir, fingerprint, "hash-of-contents")
        .map_err(|err| format!("store: {err}"))?;
    // Locate the single stored entry without reaching into the
    // private entry path (`at_dir` uses the given dir directly;
    // only `at` appends the schema version).
    let entry = std::fs::read_dir(dir.join("cache"))
        .map_err(|err| format!("list cache: {err}"))?
        .next()
        .ok_or("expected one stored mapping")?
        .map_err(|err| format!("entry: {err}"))?
        .path();
    std::fs::write(&entry, b"{not valid json").map_err(|err| format!("corrupt: {err}"))?;
    match cache.lookup_detailed(&dir, fingerprint) {
        CorpusFingerprintLookup::Corrupt(_) => Ok(()),
        other => Err(format!(
            "undecodable entry must report Corrupt, got {other:?}"
        )),
    }?;
    ignore_remove_dir_all(&dir);
    Ok(())
}

#[test]
fn corpus_fingerprint_lookup_detailed_rejects_foreign_root_entry() -> Result<(), String> {
    let dir = isolated_dir("fingerprint-lookup-foreign");
    ignore_remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).map_err(|err| format!("mkdir: {err}"))?;
    let cache = RepoCorpusFingerprintCache::at_dir(dir.join("cache"));
    let fingerprint = "0123456789abcdef";
    cache
        .store(&dir, fingerprint, "hash-of-contents")
        .map_err(|err| format!("store: {err}"))?;
    let foreign = dir.join("elsewhere");
    match cache.lookup_detailed(&foreign, fingerprint) {
        CorpusFingerprintLookup::Incompatible(_) => Ok(()),
        other => Err(format!(
            "entry stored for another root must report Incompatible, got {other:?}"
        )),
    }?;
    ignore_remove_dir_all(&dir);
    Ok(())
}

#[test]
fn file_fact_cache_zero_work_reports_empty_counters() {
    let stats = FileFactCacheStats::zero_work();
    assert_eq!(
        stats.status_label(),
        "hits_0_misses_0_corrupt_0_store_errors_0",
        "zero-work state must trace as all-zero counters"
    );
    assert!(stats.invalidated_files.is_empty());
    assert!(stats.store_failures.is_empty());
    assert_eq!(stats.store_failures_dropped, 0);
}

#[test]
fn corpus_fingerprint_returns_none_when_a_file_cannot_be_statted() -> Result<(), String> {
    let dir = isolated_dir("fingerprint-missing");
    ignore_remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).map_err(|err| format!("mkdir: {err}"))?;
    let missing = PathBuf::from("src/missing.rs");
    assert_eq!(
        corpus_fingerprint(&dir, &[missing]),
        None,
        "an un-stat-able file must degrade to None, not a fabricated fingerprint"
    );
    ignore_remove_dir_all(&dir);
    Ok(())
}

#[test]
fn fingerprint_cache_roundtrip_returns_stored_hash() -> Result<(), String> {
    let dir = isolated_dir("fingerprint-roundtrip");
    ignore_remove_dir_all(&dir);
    let root = Path::new("/repo");
    let cache = RepoCorpusFingerprintCache::at_dir(dir.clone());
    cache
        .store(root, "0123456789abcdef", "fedcba9876543210")
        .map_err(|err| format!("store: {err}"))?;

    assert_eq!(
        cache.lookup(root, "0123456789abcdef"),
        Some("fedcba9876543210".to_string()),
        "lookup should return the stored aggregate hash"
    );
    assert_eq!(
        cache.lookup(root, "aaaaaaaaaaaaaaaa"),
        None,
        "a different fingerprint must miss"
    );
    assert_eq!(
        cache.lookup(Path::new("/other-repo"), "0123456789abcdef"),
        None,
        "an entry from a different workspace root must miss"
    );

    ignore_remove_dir_all(&dir);
    Ok(())
}

#[test]
fn same_key_valid_json_fingerprint_payload_edit_is_corrupt() -> Result<(), String> {
    let stamp = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_err(|err| err.to_string())?
        .as_nanos();
    let dir = std::env::temp_dir().join(format!("ripr-integrity-fingerprint-{stamp}"));
    std::fs::create_dir(&dir).map_err(|err| err.to_string())?;
    struct OwnedDirectory(PathBuf);
    impl Drop for OwnedDirectory {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }
    let _owned = OwnedDirectory(dir.clone());
    let root = Path::new("/repo");
    let cache = RepoCorpusFingerprintCache::at_dir(dir);
    cache.store(root, "original-fingerprint", "source-content-hash")?;
    let entry = cache.entry_path("original-fingerprint");
    let bytes = std::fs::read(&entry).map_err(|err| err.to_string())?;
    let mut value: serde_json::Value =
        serde_json::from_slice(&bytes).map_err(|err| err.to_string())?;
    std::fs::write(
        &entry,
        serde_json::to_vec(&value).map_err(|err| err.to_string())?,
    )
    .map_err(|err| err.to_string())?;
    if cache.lookup(root, "original-fingerprint") != Some("source-content-hash".to_owned()) {
        return Err("reformatted valid semantic body must hit".to_owned());
    }
    let original = value.clone();
    *value
        .get_mut("files_content_hash")
        .ok_or("missing semantic hash")? =
        serde_json::Value::String("fabricated-content-hash".to_owned());
    let object = original.as_object().ok_or("envelope must be object")?;
    for (key, expected) in object {
        if key != "files_content_hash" && value.get(key) != Some(expected) {
            return Err("identity/digest must remain unchanged".to_owned());
        }
    }
    std::fs::write(
        &entry,
        serde_json::to_vec(&value).map_err(|err| err.to_string())?,
    )
    .map_err(|err| err.to_string())?;
    if !matches!(
        cache.lookup_detailed(root, "original-fingerprint"),
        CorpusFingerprintLookup::Corrupt(_)
    ) {
        return Err("same-key edited aggregate hash must be typed corruption".to_owned());
    }
    if cache.lookup(root, "original-fingerprint").is_some() {
        return Err("corruption must not supply aggregate identity to caller".to_owned());
    }
    Ok(())
}

#[test]
fn fingerprint_cache_store_is_atomic_and_leaves_no_temp_file() -> Result<(), String> {
    let dir = isolated_dir("fingerprint-atomic");
    ignore_remove_dir_all(&dir);
    let root = Path::new("/repo");
    let cache = RepoCorpusFingerprintCache::at_dir(dir.clone());
    cache
        .store(root, "0123456789abcdef", "fedcba9876543210")
        .map_err(|err| format!("store: {err}"))?;
    // Overwrite the same fingerprint: the mapping is replaced atomically.
    cache
        .store(root, "0123456789abcdef", "1111111111111111")
        .map_err(|err| format!("re-store: {err}"))?;

    let entries: Vec<PathBuf> = std::fs::read_dir(&dir)
        .map_err(|err| format!("read dir: {err}"))?
        .map(|entry| entry.map(|e| e.path()))
        .collect::<Result<_, _>>()
        .map_err(|err| format!("read entry: {err}"))?;
    assert_eq!(
        entries,
        vec![dir.join("0123456789abcdef.json")],
        "store must leave exactly one renamed entry and no temp file"
    );
    assert_eq!(
        cache.lookup(root, "0123456789abcdef"),
        Some("1111111111111111".to_string()),
        "the atomic overwrite must surface the latest mapping"
    );

    ignore_remove_dir_all(&dir);
    Ok(())
}

#[test]
fn fingerprint_cache_lookup_ignores_corrupt_entry() -> Result<(), String> {
    let dir = isolated_dir("fingerprint-corrupt");
    ignore_remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).map_err(|err| format!("mkdir: {err}"))?;
    std::fs::write(dir.join("0123456789abcdef.json"), b"{not valid json")
        .map_err(|err| format!("write corrupt entry: {err}"))?;
    let cache = RepoCorpusFingerprintCache::at_dir(dir.clone());
    assert_eq!(
        cache.lookup(Path::new("/repo"), "0123456789abcdef"),
        None,
        "a corrupt entry must degrade to a conservative miss"
    );
    ignore_remove_dir_all(&dir);
    Ok(())
}

#[test]
fn fingerprint_rebuilt_key_is_byte_identical_to_freshly_computed_key() -> Result<(), String> {
    let dir = isolated_dir("fingerprint-key-parity");
    ignore_remove_dir_all(&dir);
    let a = write_corpus_file(&dir, "src/a.rs", "pub fn a() -> i32 { 1 }\n")?;
    let b = write_corpus_file(&dir, "tests/b.rs", "#[test] fn t() {}\n")?;
    let files: Vec<(PathBuf, Vec<u8>)> = [a.clone(), b.clone()]
        .into_iter()
        .map(|relative| {
            std::fs::read(dir.join(&relative))
                .map(|bytes| (relative, bytes))
                .map_err(|err| format!("read corpus file: {err}"))
        })
        .collect::<Result<_, _>>()?;

    let state = WorkspaceState {
        workspace_root: &dir,
        files: &files,
        cfg_features: None,
        config_text: None,
        test_intent_text: None,
        suppressions_text: None,
    };
    let fresh_key = state.cache_key();

    // Persist the mapping the cold path would store, then rebuild the
    // key the way the fingerprint fast path does — with no file bytes.
    // The signature's own value is irrelevant to key parity, so this
    // uses a literal rather than `corpus_fingerprint`: the property
    // must hold on platforms that produce no signature at all (#3848).
    let fingerprint = "0123456789abcdef";
    let _ = (&a, &b);
    let cache = RepoCorpusFingerprintCache::at_dir(dir.join("fp-cache"));
    cache
        .store(&dir, fingerprint, &fresh_key.files_content_hash)
        .map_err(|err| format!("store mapping: {err}"))?;
    let stored_hash = cache
        .lookup(&dir, fingerprint)
        .ok_or("stored mapping should load")?;
    let rebuilt_key = WorkspaceKeyContext {
        rust_config: &Default::default(),
        workspace_root: &dir,
        cfg_features: None,
        config_text: None,
        test_intent_text: None,
        suppressions_text: None,
    }
    .cache_key(stored_hash);

    assert_eq!(
        fresh_key, rebuilt_key,
        "fingerprint-rebuilt key must be byte-identical to the computed key"
    );
    assert_eq!(fresh_key.filename(), rebuilt_key.filename());

    ignore_remove_dir_all(&dir);
    Ok(())
}

/// An explicit seam limit equal to the built-in default must not share cache
/// entries with it: a default cut within the repair ceiling is stored as
/// complete by the scoped inventory, and an explicit cut of the same count
/// never widens (#1887).
#[test]
fn seam_limit_key_binds_the_limit_source() {
    let default_key = seam_limit_key_for(Ok(Some((10_000, SeamLimitSource::Default))));
    let configured_key = seam_limit_key_for(Ok(Some((10_000, SeamLimitSource::Configured))));
    assert_eq!(default_key, "limit_10000");
    assert_eq!(configured_key, "limit_10000_configured");
    assert_ne!(default_key, configured_key);
    assert_eq!(seam_limit_key_for(Ok(None)), "unlimited");
    assert_eq!(seam_limit_key_for(Err("bad".to_string())), "invalid");
}

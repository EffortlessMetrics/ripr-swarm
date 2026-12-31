mod build;
mod doctests;
mod execution_context;
/// Test-only count of the index-build phases (`index_parse` /
/// `index_cached_parse`) started on the observing thread, mirroring the
/// phase names the latency trace emits (#8547 build-count proof). Thread
/// local, so parallel tests never pollute each other's counts; the parse
/// phases themselves run on the caller's thread even when their inner
/// batch work uses rayon.
#[cfg(test)]
#[path = "index_build_probe_tests.rs"]
pub(crate) mod index_build_probe;
pub(crate) use build::CachedRustIndex;
use build::MissAttribution;
pub(crate) use build::SecondaryPassGuard;
pub(in crate::analysis) use build::manifest_library_name;
pub(crate) use build::out_of_root_member_dirs;
#[cfg(test)]
pub(crate) use build::streamed_source_bytes;
pub(crate) use build::{RUST_SOURCE_NOT_UTF8_REASON, rust_source_raw_offset, rust_source_text};
pub(crate) use doctests::NATIVE_HOST_TEST_BUILD;
pub(crate) use doctests::NON_HOST_TARGET_ATOMS;
pub(crate) use doctests::SYNTHETIC_NAME as DOCTEST_FUNCTION_NAME;
pub(crate) use doctests::cfg_attr_hint_only_holds_by_default;
pub(crate) use doctests::cfg_gate_is_off_on_native_host;
pub(crate) use doctests::owner_gate_atoms;
pub(crate) use doctests::{
    cfg_operands, satisfied_condition, test_gate_is_default_enabled, top_level_all_operands,
};
pub(crate) use execution_context::ExecutionContext;
pub(in crate::analysis) use role_composition::discovered_test_root_directory;
pub(in crate::analysis) use role_composition::resolve_relative as resolve_relative_module_path;
pub(crate) use role_composition::unindexed_files_in_skipped_targets;
pub(in crate::analysis) use role_composition::withhold_unrun_tests;
pub(crate) mod cfg_predicates;
pub(crate) mod drop_in;
mod harness_registry;
mod includes;
mod index;
pub(crate) mod inert_attribute;
mod invisible_owners;
mod local_test_alias;
mod macro_generated_owners;
pub(in crate::analysis) use macro_generated_owners::{
    GeneratedOwnerChange, generated_owner_change, macro_generated_owner,
    macro_generated_owner_before,
};
mod macro_generated_tests;
pub(crate) mod macro_visibility;
pub(crate) mod resource_dependencies;

/// The index builder's macro-generated test registration, for fixtures that
/// assemble an index by hand.
#[cfg(test)]
pub(crate) fn register_macro_generated_tests_for_test(index: &mut model::RustIndex) {
    // Fixtures install no cancellation token, so the registration cannot
    // abort here.
    let _ = macro_generated_tests::register_macro_generated_tests(index);
}
mod bolero;
#[cfg(test)]
mod bolero_tests;
pub(crate) mod member_crates;
mod model;
mod package_scope;
pub(crate) use package_scope::PackageScope;
pub(in crate::analysis) use package_scope::is_standard_macro;
mod parameterized_tests;
mod process_memo;
pub(crate) use process_memo::enable_process_fact_memo;
mod proptest;
#[cfg(test)]
mod proptest_tests;
mod role_composition;
pub(crate) mod skipped_sources;
mod stray_files;

#[cfg(test)]
pub(crate) fn compose_fixture_source_roles(index: &mut RustIndex, root: &Path) {
    role_composition::compose_index_source_roles(index, root);
}
mod quickcheck_generator;
pub(crate) mod rebound_assertion_roots;
mod renamed_import_calls;
pub(crate) use quickcheck_generator::is_generator_subject;
#[cfg(test)]
mod quickcheck_generator_tests;
mod test_helpers;
mod test_styles;
pub(crate) mod trybuild_pass;
pub(crate) use test_styles::BUILT_IN_TEST_ATTRIBUTE_PATHS;

use std::path::{Path, PathBuf};

use crate::config::TestHarnessRegistration;

/// Normalize local roles in reconstructed source with the same authorities as
/// ordinary indexing. External composition is intentionally supplied separately
/// by the caller's indexed context, rather than guessed from an isolated file.
pub(crate) fn normalize_reconstructed_source_roles(
    index: &mut RustIndex,
    root: &Path,
    registrations: &[TestHarnessRegistration],
) -> Result<(), String> {
    let providers = crate::analysis::workspace::ProviderPass::new(root);
    parameterized_tests::promote_explicit_test_case_functions(index);
    index.refresh_memberships()?;
    test_styles::normalize_index_test_styles(index)?;
    index.refresh_memberships()?;
    proptest::register_proptest_tests(index, &providers)?;
    index.refresh_memberships()?;
    bolero::register_bolero_tests(index, &providers)?;
    index.refresh_memberships()?;
    harness_registry::apply_registrations(index, root, registrations);
    index.finalize()
}

pub fn build_index(root: &Path, files: &[PathBuf]) -> Result<model::RustIndex, String> {
    build_index_with_test_harnesses(root, files, &[])
}

/// Index construction with the repository-governed harness registry
/// (#3532) applied: exact registrations derive typed subject and
/// limitation facts after the ordinary role authorities run. Without
/// registrations the result is identical to [`build_index`].
pub fn build_index_with_test_harnesses(
    root: &Path,
    files: &[PathBuf],
    registrations: &[TestHarnessRegistration],
) -> Result<model::RustIndex, String> {
    let mut index = index_phase("index_parse", || build::build_index(root, files))?;
    index_phase("index_parameterized_tests", || {
        parameterized_tests::promote_explicit_test_case_functions(&mut index);
        index.refresh_memberships()
    })?;
    index_phase("index_test_styles", || {
        test_styles::normalize_index_test_styles(&mut index)?;
        index.refresh_memberships()
    })?;
    // #5334: same-file macro_rules! test generators, expanded in one
    // bounded shape. After the style normalizer, which rebuilds
    // tests from parsed functions and has none for a generated test.
    index_phase("index_macro_generated_tests", || {
        macro_generated_tests::register_macro_generated_tests(&mut index)?;
        index.refresh_memberships()
    })?;
    let providers = index.drop_in_manifests.providers_for(root);
    index_phase("index_proptest_tests", || {
        proptest::register_proptest_tests(&mut index, &providers)?;
        index.refresh_memberships()
    })?;
    index_phase("index_bolero_tests", || {
        bolero::register_bolero_tests(&mut index, &providers)?;
        index.refresh_memberships()
    })?;
    // Composition runs strictly after the normalizer: the normalizer
    // recomputes every role from same-file text and would stomp composed
    // roles (#3533). Composed grants only ever upgrade `Production` to the
    // evidence-only `CfgTestModule`, never the reverse. The workspace root
    // anchors crate-root identity for default module resolution.
    index_phase("index_role_composition", || {
        role_composition::compose_index_source_roles(&mut index, root);
        Ok(())
    })?;
    // Explicit harness registrations are the most specific authority, so
    // they run after composition and a composed generic grant can never
    // overwrite a registered subject's role (#3532). The workspace root
    // anchors the Cargo target metadata validation (#3608).
    index_phase("index_harness_registry", || {
        harness_registry::apply_registrations(&mut index, root, registrations);
        Ok(())
    })?;
    // #6648: doc examples rustdoc runs. After composition, whose module
    // edges decide which files belong to the library.
    index_phase("index_doctests", || {
        doctests::register_doctests(&mut index);
        index.refresh_memberships()
    })?;
    index_phase("index_trybuild_pass", || {
        index.trybuild_pass_limitations =
            trybuild_pass::register_trybuild_pass_tests(&mut index, root)?;
        index.refresh_memberships()
    })?;
    // Helper crediting reads final roles, so it runs after every role
    // authority.
    index_phase("index_test_helper_credit", || {
        test_helpers::credit_same_file_assertion_helpers(&mut index);
        test_helpers::credit_same_file_assertion_macros(&mut index);
        // #10150: after crediting, so a helper's or macro's qualified
        // assertion faces the same manifest check as a written one.
        rebound_assertion_roots::mark_rebound_root_assertions_unknown(&mut index);
        Ok(())
    })?;
    index.finalize()?;
    Ok(index)
}

/// Parsed facts only, through the same file-fact cache: no role
/// composition, harness registration or helper crediting. For scans that
/// read call and body facts by name and keep every function and test
/// whatever its role (the #5320 reach closure).
pub(crate) fn parse_loaded_files_with_cache(
    root: &Path,
    files: &[(PathBuf, Vec<u8>)],
) -> Result<RustIndex, String> {
    let mut cached = index_phase("index_cached_parse", || {
        build::build_index_from_loaded_files_with_cache(root, files, MissAttribution::Skipped)
    })?;
    cached.index.finalize()?;
    Ok(cached.index)
}

/// Legacy retain-everything oracle for the streaming path (#4996): all
/// production inventory builds stream from disk, so only tests use this.
#[cfg(test)]
pub(crate) fn build_index_from_loaded_files_with_cache_and_test_harnesses(
    root: &Path,
    files: &[(PathBuf, Vec<u8>)],
    registrations: &[TestHarnessRegistration],
) -> Result<build::CachedRustIndex, String> {
    build_cached_index_with_test_harnesses(root, files, registrations, MissAttribution::Named, true)
}

/// [`build_index_from_loaded_files_with_cache_and_test_harnesses`] for
/// callers that never report which cache entries a miss replaced (diff
/// analysis): it skips the whole-cache read that names them.
pub(crate) fn build_analysis_index_from_loaded_files(
    root: &Path,
    files: &[(PathBuf, Vec<u8>)],
    registrations: &[TestHarnessRegistration],
) -> Result<build::CachedRustIndex, String> {
    build_cached_index_with_test_harnesses(
        root,
        files,
        registrations,
        MissAttribution::Skipped,
        false,
    )
}

/// [`build_analysis_index_from_loaded_files`] for an index a later
/// [`reuse_cached_index_in_run`] may extend (the diff pipeline's admission
/// core). It keeps the parsed index beside the processed one: the post-parse
/// passes rewrite test bodies and append credited assertions, so running
/// them again over their own output drops or double-credits those tests
/// (#21723). The extension starts from the parsed index instead and runs
/// every pass once.
pub(crate) fn build_extensible_analysis_index_from_loaded_files(
    root: &Path,
    files: &[(PathBuf, Vec<u8>)],
    registrations: &[TestHarnessRegistration],
) -> Result<build::CachedRustIndex, String> {
    build_cached_index_with_test_harnesses(
        root,
        files,
        registrations,
        MissAttribution::Skipped,
        true,
    )
}

/// Whether `files` are exactly the indexed files with the indexed text.
fn files_match_index(cached: &build::CachedRustIndex, files: &[(PathBuf, Vec<u8>)]) -> bool {
    let indexed = cached.index.files();
    let distinct: std::collections::BTreeSet<&Path> =
        files.iter().map(|(path, _)| path.as_path()).collect();
    indexed.len() == distinct.len()
        && files.iter().all(|(path, bytes)| {
            indexed.get(path).is_some_and(|facts| {
                let source: &str = facts.data().source.as_ref();
                build::rust_source_text(bytes).text == source
            })
        })
}

/// Reuse an already-built cached index as the index for `files` (#8547):
/// files whose indexed source still matches the loaded bytes are kept
/// as-is, added files are parsed through the file-fact cache into the core
/// as parsed, and the shared post-parse phases run once over the merged
/// index (#21723). A dropped or changed file, or a core without its parsed
/// copy, builds fresh. When nothing changed, the index is returned without
/// another build or post-parse pass. Run-scoped manifest/export authority and dependent query memos are
/// refreshed because auxiliary inputs need not be among the indexed files.
#[cfg(test)]
pub(crate) fn reuse_cached_index_with_loaded_files(
    cached: build::CachedRustIndex,
    root: &Path,
    files: &[(PathBuf, Vec<u8>)],
    registrations: &[TestHarnessRegistration],
) -> Result<build::CachedRustIndex, String> {
    reuse_cached_index(cached, root, files, registrations, false)
}

/// [`reuse_cached_index_with_loaded_files`] for an index built earlier in the
/// same analysis run from the same root (the diff pipeline's admission probe
/// core). The run reads one consistent view of provider, target and runner
/// configuration, so when the loaded files are exactly the indexed files the
/// index is served as built instead of being rebuilt from the fact cache to
/// re-derive property-test authority that cannot have moved. Any added,
/// changed or dropped file takes the ordinary path.
pub(crate) fn reuse_cached_index_in_run(
    cached: build::CachedRustIndex,
    root: &Path,
    files: &[(PathBuf, Vec<u8>)],
    registrations: &[TestHarnessRegistration],
) -> Result<build::CachedRustIndex, String> {
    reuse_cached_index(cached, root, files, registrations, true)
}

fn reuse_cached_index(
    mut cached: build::CachedRustIndex,
    root: &Path,
    files: &[(PathBuf, Vec<u8>)],
    registrations: &[TestHarnessRegistration],
    same_run: bool,
) -> Result<build::CachedRustIndex, String> {
    if cached
        .index
        .drop_in_manifests
        .root()
        .is_some_and(|previous| previous != root)
    {
        return fresh_build_keeping_run_stats(cached, root, files, registrations, false);
    }
    if !same_run {
        cached.index.drop_in_manifests = drop_in::DropInManifests::new(root);
    }
    if same_run && files_match_index(&cached, files) {
        // Invariant: `registrations` is ignored here because the core was
        // built in this run with the same `options.test_harnesses` the
        // caller passes now; a caller with different registrations must not
        // use the same-run form.
        // #11810: a local macro exporter or its selected manifest can change
        // without changing the indexed Rust files. Do not retain a cached
        // absent/present export or the assertion sites derived from it.
        cached.index.member_crates = member_crates::MemberCrates::new(root);
        cached.index.call_identity_memos.clear();
        // Nothing extends this index again in the run.
        cached.unprocessed = None;
        return Ok(cached);
    }
    // Provider, target and runner configuration can change with unchanged
    // Rust bytes. Rebuild the post-parse authority from cached raw facts; do
    // not reuse a formerly admitted or formerly refused property generation.
    // Within one run (`same_run`) the configuration cannot have moved, and the
    // extension below starts from the parsed core and runs every pass once
    // over the merged index, so it equals a fresh build without re-decoding
    // the fact cache.
    if !same_run
        && (!cached.index.proptest_receipts.is_empty()
            || !cached.index.bolero_receipts.is_empty()
            || cached.index.files().iter().any(|(_, file)| {
                (!file.used_lexical_fallback
                    && file.source.contains("bolero")
                    && !crate::analysis::syntax::bolero_profiles(&file.source).is_empty())
                    || file.unresolved_property_macros.iter().any(|property| {
                        matches!(
                            property.name.as_str(),
                            "proptest" | "proptest::proptest" | "::proptest::proptest"
                        )
                    })
            }))
    {
        return fresh_build_keeping_run_stats(cached, root, files, registrations, same_run);
    }
    let kept: std::collections::BTreeSet<&Path> =
        files.iter().map(|(path, _)| path.as_path()).collect();
    let mut extras: Vec<(PathBuf, Vec<u8>)> = Vec::new();
    for (path, bytes) in files {
        let current = cached.index.files().get(path).is_some_and(|facts| {
            // The stored source is the decoded text (BOM stripped, invalid
            // bytes replaced), so compare against the same decoding.
            let source: &str = facts.data().source.as_ref();
            build::rust_source_text(bytes).text == source
        });
        if !current {
            extras.push((path.clone(), bytes.clone()));
        }
    }
    let dropped: Vec<PathBuf> = cached
        .index
        .files()
        .iter()
        .map(|(path, _)| path.clone())
        .filter(|path| !kept.contains(path.as_path()))
        .collect();
    if extras.is_empty() && dropped.is_empty() {
        // #11810: a local macro exporter or its selected manifest can change
        // without changing the indexed Rust files. Do not retain a cached
        // absent/present export or the assertion sites derived from it.
        cached.index.member_crates = member_crates::MemberCrates::new(root);
        // #20863: a file that discovery skips is in no reuse comparison.
        cached.index.skipped_rust_sources = std::sync::OnceLock::new();
        cached.index.call_identity_memos.clear();
        // #5171: embedded resource bytes are not part of the Rust-file reuse
        // comparison; refresh producer-owned edges from the current workspace.
        resource_dependencies::attach_resource_dependencies(root, &mut cached.index);
        cached.unprocessed = None;
        return Ok(cached);
    }
    // Post-processing is only incrementally exact when the file set grows by
    // leaf additions. A dropped file can retract module provenance and helper
    // credits already applied to retained files; that cannot be undone in
    // place, so fail closed to a fresh build over exactly `files` (verdicts
    // equal a non-reusing build). A changed file (an extra replacing an
    // indexed path) retracts too: `remove_file` leaves include
    // parents/targets/limitations and module provenance derived from the old
    // bytes in place. An added file with an `include!` directive is checked
    // after the merge instead (`includes_exact` below).
    let retracts = !dropped.is_empty()
        || extras
            .iter()
            .any(|(path, _)| cached.index.files().get(path).is_some());
    // Only a retained target can be re-parented in place: an added target
    // reaches the merged resolution unrebased, as in a fresh build.
    let added: std::collections::BTreeSet<&Path> =
        extras.iter().map(|(path, _)| path.as_path()).collect();
    let retained: std::collections::BTreeSet<&Path> = kept.difference(&added).copied().collect();
    let rebases_includes = extras.iter().any(|(path, bytes)| {
        includes::added_file_may_rebase_includes(
            path,
            &build::rust_source_text(bytes).text,
            &retained,
        )
    });
    if retracts || rebases_includes {
        trace_reuse_fallback(if retracts {
            "retracts"
        } else {
            "include_targets_kept_file"
        });
        #[cfg(test)]
        index_build_probe::record_include_rebase();
        return fresh_build_keeping_run_stats(cached, root, files, registrations, same_run);
    }
    // From here `dropped` is empty and `extras` is not: every other shape
    // returned above.
    // Since #21723 the extension starts from parsed facts, so the fallbacks
    // below that guard state composed onto retained files (`withheld`,
    // `unknowable`) are conservative: they cost a rebuild, never a verdict.
    // #12947: composition withholds the tests of a file outside every module
    // tree by clearing them, and a later pass that no longer withholds them
    // rebuilds them from the function facts, which is not the parser's own
    // test fact a fresh build keeps. So a file the core withheld that the
    // merge links again (an include limitation, a new module edge) falls
    // back when it then has tests (checked below).
    // #14962: tests withheld because `cargo test` skips every root of the
    // file's module tree revive the same way when the merge adds a live
    // root (a `src/main.rs` that declares the shared module).
    let withheld: Vec<PathBuf> = cached
        .index
        .files()
        .iter()
        .filter(|(path, facts)| {
            facts.role_provenance.outside_module_tree
                || cached.index.cargo_test_skipped_files.contains(*path)
        })
        .map(|(path, _)| path.clone())
        .collect();
    if !extras.is_empty() {
        // #21723: the passes below are not repeatable over their own output,
        // so the extension starts from the core as parsed. A core built
        // without that copy cannot be extended exactly: fresh build.
        let Some(unprocessed) = cached.unprocessed.take() else {
            trace_reuse_fallback("no_unprocessed_core");
            #[cfg(test)]
            index_build_probe::record_include_rebase();
            return fresh_build_keeping_run_stats(cached, root, files, registrations, same_run);
        };
        // The extension below installs the current drop-in manifests itself.
        cached.index = *unprocessed;
        let (stats, includes_exact) = index_phase("index_cached_parse", || {
            build::extend_index_from_loaded_files_with_cache(&mut cached.index, root, &extras)
        })?;
        cached.file_fact_cache.merge_from(&stats);
        // #12947: an added file's `include!` directive re-resolves every
        // include edge over the merged index. Rebased identities and
        // composed roles of retained files cannot be re-parented in place,
        // so the extension stands only when the retained files' include view
        // is unchanged (an added directive that only names a target outside
        // the index, in an index that already had an unresolved include,
        // changes none). Otherwise fail closed to a fresh build.
        if !includes_exact {
            trace_reuse_fallback("retained_include_view_changed");
            #[cfg(test)]
            index_build_probe::record_include_rebase();
            return fresh_build_keeping_run_stats(cached, root, files, registrations, same_run);
        }
        // An added file that makes module composition unknowable (lexical
        // fallback emits no `mod` declarations; an unknown `#[path]` target
        // may compile any file) flips workspace-wide `outside_module_tree`
        // provenance that retained files already carry and that composition
        // only writes when non-empty, so the stale claim cannot be undone in
        // place. Fail closed to a fresh build.
        let unknowable = extras.iter().any(|(path, _)| {
            cached.index.files().get(path).is_some_and(|facts| {
                facts.used_lexical_fallback
                    || facts.module_declarations.iter().any(|declaration| {
                        declaration.path_target == model::ModulePathTarget::Unknown
                    })
            })
        });
        if unknowable {
            trace_reuse_fallback("unknowable_module_composition");
            return fresh_build_keeping_run_stats(cached, root, files, registrations, same_run);
        }
    }
    let mut hash = crate::analysis::seam_cache::FilesContentHashBuilder::new();
    for (path, bytes) in files {
        hash.push(path, bytes);
    }
    cached.files_content_hash = hash.finish();
    let processed = post_process_cached_index(cached, root, registrations)?;
    // A revived file without tests differs in nothing a fresh build keeps.
    let revived = withheld.iter().any(|path| {
        processed.index.files().get(path).is_some_and(|facts| {
            !facts.role_provenance.outside_module_tree
                && !processed.index.cargo_test_skipped_files.contains(path)
                && !facts.tests.is_empty()
        })
    });
    if revived {
        trace_reuse_fallback("withheld_tests_revived");
        #[cfg(test)]
        index_build_probe::record_include_rebase();
        return fresh_build_keeping_run_stats(processed, root, files, registrations, same_run);
    }
    Ok(processed)
}

/// Fresh build over exactly `files` after a reuse that cannot be extended in
/// place. The discarded same-run core keeps its analysis facts out of the
/// result, but the file-fact cache work it already did (lookups, stores and
/// store failures) is real and stays in the receipt (#4975).
fn fresh_build_keeping_run_stats(
    cached: build::CachedRustIndex,
    root: &Path,
    files: &[(PathBuf, Vec<u8>)],
    registrations: &[TestHarnessRegistration],
    same_run: bool,
) -> Result<build::CachedRustIndex, String> {
    let prior = same_run.then(|| cached.file_fact_cache.clone());
    drop(cached);
    let mut fresh = build_cached_index_with_test_harnesses(
        root,
        files,
        registrations,
        MissAttribution::Skipped,
        false,
    )?;
    if let Some(mut merged) = prior {
        // Earlier work first, so the capped store-failure rows keep run order.
        merged.merge_from(&fresh.file_fact_cache);
        fresh.file_fact_cache = merged;
    }
    Ok(fresh)
}

fn build_cached_index_with_test_harnesses(
    root: &Path,
    files: &[(PathBuf, Vec<u8>)],
    registrations: &[TestHarnessRegistration],
    attribution: MissAttribution,
    keep_unprocessed: bool,
) -> Result<build::CachedRustIndex, String> {
    let cached = index_phase("index_cached_parse", || {
        build::build_index_from_loaded_files_with_cache(root, files, attribution)
    })?;
    let unprocessed = keep_unprocessed.then(|| Box::new(cached.index.clone()));
    let mut processed = post_process_cached_index(cached, root, registrations)?;
    processed.unprocessed = unprocessed;
    Ok(processed)
}

/// Every post-parse phase, shared by the loaded and streaming builders so
/// the two can never drift (#4996).
fn post_process_cached_index(
    mut cached: build::CachedRustIndex,
    root: &Path,
    registrations: &[TestHarnessRegistration],
) -> Result<build::CachedRustIndex, String> {
    index_phase("index_parameterized_tests", || {
        parameterized_tests::promote_explicit_test_case_functions(&mut cached.index);
        cached.index.refresh_memberships()
    })?;
    index_phase("index_test_styles", || {
        test_styles::normalize_index_test_styles(&mut cached.index)?;
        cached.index.refresh_memberships()
    })?;
    // #5334: same-file macro_rules! test generators, expanded in one
    // bounded shape. After the style normalizer, which rebuilds
    // tests from parsed functions and has none for a generated test.
    index_phase("index_macro_generated_tests", || {
        macro_generated_tests::register_macro_generated_tests(&mut cached.index)?;
        cached.index.refresh_memberships()
    })?;
    let providers = cached.index.drop_in_manifests.providers_for(root);
    index_phase("index_proptest_tests", || {
        proptest::register_proptest_tests(&mut cached.index, &providers)?;
        cached.index.refresh_memberships()
    })?;
    index_phase("index_bolero_tests", || {
        bolero::register_bolero_tests(&mut cached.index, &providers)?;
        cached.index.refresh_memberships()
    })?;
    index_phase("index_role_composition", || {
        role_composition::compose_index_source_roles(&mut cached.index, root);
        Ok(())
    })?;
    // Explicit harness registrations are the most specific authority, so
    // they run after composition and a composed generic grant can never
    // overwrite a registered subject's role (#3532). The workspace root
    // anchors the Cargo target metadata validation (#3608); the verdict
    // is recomputed after cache retrieval, so a manifest edit re-validates
    // immediately.
    index_phase("index_harness_registry", || {
        harness_registry::apply_registrations(&mut cached.index, root, registrations);
        Ok(())
    })?;
    // #6648: doc examples rustdoc runs. After composition, whose module
    // edges decide which files belong to the library.
    index_phase("index_doctests", || {
        doctests::register_doctests(&mut cached.index);
        cached.index.refresh_memberships()
    })?;
    index_phase("index_trybuild_pass", || {
        cached.index.trybuild_pass_limitations =
            trybuild_pass::register_trybuild_pass_tests(&mut cached.index, root)?;
        cached.index.refresh_memberships()
    })?;
    // Helper crediting reads final roles, so it runs after every role
    // authority.
    index_phase("index_test_helper_credit", || {
        test_helpers::credit_same_file_assertion_helpers(&mut cached.index);
        test_helpers::credit_same_file_assertion_macros(&mut cached.index);
        // #10150: after crediting, so a helper's or macro's qualified
        // assertion faces the same manifest check as a written one.
        rebound_assertion_roots::mark_rebound_root_assertions_unknown(&mut cached.index);
        Ok(())
    })?;
    cached.index.finalize()?;
    Ok(cached)
}

/// Streaming twin of
/// [`build_index_from_loaded_files_with_cache_and_test_harnesses`]
/// (issue #4996): identical post-processing over an index built from
/// on-demand reads, so production inventory never retains the whole raw
/// source corpus.
pub(crate) fn build_index_from_paths_with_cache_and_test_harnesses(
    root: &Path,
    paths: &[PathBuf],
    registrations: &[TestHarnessRegistration],
) -> Result<build::CachedRustIndex, String> {
    build_index_from_paths_with_cache_and_test_harnesses_and_consumed(
        root,
        paths,
        registrations,
        None,
        std::sync::Arc::new(crate::analysis::workspace::ProviderPass::new(root)),
    )
}

pub(crate) fn build_index_from_paths_with_cache_and_test_harnesses_and_consumed(
    root: &Path,
    paths: &[PathBuf],
    registrations: &[TestHarnessRegistration],
    consumed: Option<&mut crate::analysis::consumed_source::ConsumedRustSources>,
    providers: std::sync::Arc<crate::analysis::workspace::ProviderPass>,
) -> Result<build::CachedRustIndex, String> {
    let mut cached = index_phase("index_cached_parse", || match consumed {
        Some(consumed) => build::build_index_from_paths_with_cache_and_consumed(
            root,
            paths,
            MissAttribution::Named,
            Some(consumed),
        ),
        None => build::build_index_from_paths_with_cache(root, paths, MissAttribution::Named),
    })?;
    cached.index.drop_in_manifests = drop_in::DropInManifests::with_providers(providers);
    post_process_cached_index(cached, root, registrations)
}

// The Cargo-validated file-wide harness evidence grant (#3608) is shared
// by every role surface (diff seeding, seam inventory, LSP scope) so a
// misdeclared registration degrades identically everywhere.
pub(crate) use harness_registry::validated_file_wide_harness_targets;
pub(crate) use test_helpers::{
    expanded_assertion_view, imported_forwarding_calls, unread_bound_assertion_macro,
};
pub(crate) use test_styles::attributes_define_mutants_skip;
pub(crate) use test_styles::attributes_define_proof_harness;
pub(crate) use test_styles::attributes_define_test;

// Keep compilation-unit rebasing available at the facts facade for index consumers.
pub(crate) use includes::compilation_unit_path_from_parents;
pub(crate) use includes::literal_include_fragments;
pub(crate) use includes::repository_relative_target;
pub use index::{FactSlice, FileData, FileFactsView};
pub(crate) use local_test_alias::imported_test_alias_crate;
#[cfg(test)]
pub(crate) use model::OwnedRustIndex;
pub use model::{
    BindingScopeEnd, CallFact, CallText, FileFacts, FunctionContainer, FunctionFact,
    FunctionImplContext, FunctionItemFact, FunctionSourceRole, FunctionSummary,
    HarnessLimitationFact, HarnessSelectorCapability, HarnessSubjectClaim, HarnessSubjectFact,
    LetBindingFact, LiteralFact, MacroGeneratedOrigin, ModuleDeclarationFact, ModulePathTarget,
    OracleFact, ProbeShapeFact, ProbeShapeKind, ResolvedIncludeParent, ReturnFact,
    RustIncludeLimitation, RustIndex, SharedFactSlice, SourceRoleProvenance,
    SourceRoleProvenanceEdge, SourceRoleProvenanceEdgeKind, SourceText, TestFact, TestSummary,
    UnresolvedPropertyMacroFact,
};
// Hot evidence loops hash each indexed file once and validate by digest.
pub(crate) use model::EvidencePassFilesystemCurrentness;
pub(crate) use model::WorkspaceFileAuthority;
#[cfg(test)]
pub(crate) use model::WorkspaceRootAuthority;
pub(crate) use model::probe_shape_position;
pub(crate) use model::source_digest;

/// Names, on the opt-in latency stream, why index reuse fell back to a fresh
/// build, so a trace shows when the extension path is not taken.
fn trace_reuse_fallback(reason: &str) {
    if std::env::var_os("RIPR_REPO_EXPOSURE_LATENCY_TRACE").is_some() {
        eprintln!(
            "ripr_repo_exposure_latency phase=index_reuse_fallback status={reason} duration_ms=0"
        );
    }
}

/// Phase tracing extends the existing opt-in latency stream; normal output is
/// unchanged. A cancelled intermediate index is never returned as complete.
fn index_phase<T>(name: &str, work: impl FnOnce() -> Result<T, String>) -> Result<T, String> {
    #[cfg(test)]
    if matches!(name, "index_parse" | "index_cached_parse") {
        index_build_probe::record();
    }
    crate::analysis::cancellation::checkpoint()?;
    let started = std::time::Instant::now();
    let trace = std::env::var_os("RIPR_REPO_EXPOSURE_LATENCY_TRACE").is_some();
    if trace {
        eprintln!("ripr_repo_exposure_latency phase={name} status=start duration_ms=0");
    }
    let result = work();
    if trace {
        let status = if result.is_ok() { "finished" } else { "failed" };
        eprintln!(
            "ripr_repo_exposure_latency phase={name} status={status} duration_ms={}",
            started.elapsed().as_millis()
        );
    }
    let value = result?;
    crate::analysis::cancellation::checkpoint()?;
    Ok(value)
}

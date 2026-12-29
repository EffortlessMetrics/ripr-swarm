//! Process-lifetime cache for combined TypeScript per-file facts (#10071).
//!
//! One analysis run used to parse a changed source file up to four times:
//! the phase-1 parse-error check, owner extraction (#10044), per-file export
//! facts for the re-export index (#10063), and the phase-2 parse facts
//! (#10051). `FileFacts` derives all four outputs from ONE oxc parse per
//! `(path, content, workspace_root, alias_map)`, measured on a 5 MB changed
//! file as ~4 parses -> 1 per save.
//!
//! Owner extraction and the phase-2 facts are pure functions of `(relative
//! path, source bytes)`; the export facts resolve import specifiers through
//! the workspace root and the tsconfig alias map. The combined key
//! therefore carries, alongside the normalized path, source length, and
//! content fingerprint, a digest of the workspace root and the full
//! `TsAliasMap` (see [`TsAliasMap::cache_digest`]), exactly like the old
//! export-facts key. Any change to the file set, the tsconfig, or a file's
//! bytes misses and re-parses that file only — unchanged files reuse their
//! facts, so a one-file edit re-parses one file instead of the workspace.
//!
//! The cache key carries the normalized relative path, the source length,
//! and a 128-bit content fingerprint, so a stale entry can never be served
//! after an edit: any byte change misses and re-extracts. Only successful
//! extractions of files that passed the capped-read gate are ever cached
//! (the call site only reaches the cache for sources already in the
//! `source_cache`), and the per-file caps are deterministic functions of
//! the same bytes, so caching cannot bypass a read limit. Files that fail
//! the nesting budget or whose worker cannot run are NOT cached (the caller
//! skips them exactly as before); parse errors cache the default (empty)
//! facts with the parse-error reason, matching each consumer's previous
//! parse-error contract.
//!
//! Entries are bounded by count and approximate retained bytes; exceeding
//! either bound clears the whole cache, which is correctness-neutral (it
//! only costs re-extraction).
//!
//! Unlike [`DirectoryModuleCacheScope`] this cache is deliberately NOT
//! scoped per run: cross-run reuse on one thread is the entire point for
//! the LSP. Test extraction is NOT routed through the combined facts
//! because `promote_committed_snapshots` reads `__snapshots__` files, so the
//! analysis of a test file is not a pure function of its content. The
//! extraction itself (`extract_tests_with_expansion`) is: it reads only
//! `(path, source)`. [`test_extraction_cached`] caches that pure step in a
//! separate cache keyed by path and content, and the caller runs snapshot
//! promotion on a clone of the cached tests every run, so a changed or new
//! snapshot file is still seen (#10017).

use std::cell::RefCell;
use std::collections::HashMap;
use std::hash::{Hash, Hasher};
use std::path::Path;
use std::rc::Rc;

use oxc_parser::Parser;

use super::owners::{PhaseTwoFacts, owners_from_program, phase_two_facts_from_program};
use super::parse::parse_on_worker;
use super::paths::normalized_path;
use super::related_tests::ModuleExportFacts;
use super::source_type_for;
use super::tsconfig::TsAliasMap;
use super::types::TypeScriptOwner;

/// Entry-count bound for the process-lifetime cache. Clearing on overflow
/// is correctness-neutral, so the bound only trades re-extraction work.
const MAX_ENTRIES: usize = 2048;

/// Approximate retained-bytes bound (sources plus one facts struct per
/// entry: owner vec, export-facts vectors, and phase-2 fact vectors).
const MAX_APPROX_BYTES: usize = 256 * 1024 * 1024;

/// Identity of one extraction: where the source lives, how long it is, and
/// a fingerprint of its bytes. Any edit changes the fingerprint and/or the
/// length, so a lookup can never serve facts for stale content. The
/// combined facts cache (#10071) keys every per-file computation —
/// owners (#10044), export facts (#10063), and phase-2 facts (#10051) —
/// by one identical content-plus-resolution identity.
#[derive(Clone, PartialEq, Eq, Hash)]
pub(crate) struct CacheKey {
    pub(crate) path: String,
    pub(crate) source_len: usize,
    pub(crate) fingerprint: (u64, u64),
}

/// A 128-bit fingerprint of every input the facts depend on: workspace
/// root, alias-map digest, path, and source bytes. Moved unchanged from the
/// deleted export-facts cache (#10063); now the fingerprint of the combined
/// facts cache (#10071). `DefaultHasher::new` is keyed deterministically
/// within a process, which is all the cache needs.
///
/// One pass over the source bytes: the first lane hashes every input; the
/// second lane hashes the finished first lane plus the identity metadata
/// instead of re-reading the source (#10087 follow-up). The pair keeps the
/// (u64, u64) shape, both lanes stay deterministic per process, and a
/// process-lifetime cache capped at a few thousand entries sits far below
/// the birthday bound of even a single 64-bit lane.
pub(crate) fn facts_fingerprint(
    workspace_root: &Path,
    alias_digest: (u64, u64),
    path: &str,
    source: &str,
) -> (u64, u64) {
    let mut first = std::collections::hash_map::DefaultHasher::new();
    first.write_u8(0xA7);
    workspace_root.hash(&mut first);
    first.write_u64(alias_digest.0);
    first.write_u64(alias_digest.1);
    first.write_u8(0x00);
    first.write(path.as_bytes());
    first.write_u8(0x00);
    first.write(source.as_bytes());
    let first = first.finish();
    let mut second = std::collections::hash_map::DefaultHasher::new();
    second.write_u8(0x5C);
    second.write_u64(first);
    second.write_u64(source.len() as u64);
    second.write_u64(alias_digest.1);
    second.write_u64(alias_digest.0);
    second.write(path.as_bytes());
    second.write_u8(0x00);
    workspace_root.hash(&mut second);
    (first, second.finish())
}

/// All per-file facts derived from one oxc parse (#10071): parse status,
/// owners, export facts, and phase-2 facts. One parse per (path, content,
/// root, alias-map) replaces the four separate parses per save.
#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub(crate) struct FileFacts {
    /// `None` when the source parsed cleanly; otherwise the same
    /// `"N parser error(s): <first message>"` string `parse_error_reason`
    /// produces. Parse-error files cache default facts (empty owners,
    /// default export facts, default phase-2 facts) — matching each
    /// consumer's previous parse-error contract.
    pub(crate) parse_error: Option<String>,
    pub(crate) owners: Vec<TypeScriptOwner>,
    pub(crate) export_facts: super::related_tests::ModuleExportFacts,
    pub(crate) phase_two: super::owners::PhaseTwoFacts,
}

struct FileFactsCache {
    entries: HashMap<CacheKey, Rc<FileFacts>>,
    approx_bytes: usize,
    max_entries: usize,
    max_approx_bytes: usize,
}

impl FileFactsCache {
    /// Bounds a fresh cache; `Default` installs the production constants.
    fn with_bounds(max_entries: usize, max_approx_bytes: usize) -> Self {
        Self {
            entries: HashMap::new(),
            approx_bytes: 0,
            max_entries,
            max_approx_bytes,
        }
    }

    fn entry_bytes(key: &CacheKey, facts: &FileFacts) -> usize {
        // Phase-2 portion mirrors the deleted phase-two cache (#10051):
        // gap-shape/enum-member/ambient-range sizes plus enum identity
        // string lengths.
        let phase_two_bytes = facts
            .phase_two
            .gap_shapes
            .len()
            .saturating_mul(std::mem::size_of::<super::owners::GapShape>())
            .saturating_add(
                facts
                    .phase_two
                    .private_member_boundaries
                    .len()
                    .saturating_mul(std::mem::size_of::<(usize, usize)>()),
            )
            .saturating_add(
                facts
                    .phase_two
                    .enum_members
                    .len()
                    .saturating_mul(std::mem::size_of::<super::owners::EnumMember>()),
            )
            .saturating_add(
                facts
                    .phase_two
                    .ambient_ranges
                    .len()
                    .saturating_mul(std::mem::size_of::<(usize, usize)>()),
            )
            .saturating_add(
                facts
                    .phase_two
                    .enum_members
                    .iter()
                    .map(|member| member.identity.len())
                    .sum::<usize>(),
            )
            .saturating_add(
                facts
                    .phase_two
                    .probe_shapes
                    .len()
                    .saturating_mul(std::mem::size_of::<super::owners::ProbeShapeFact>()),
            );
        key.source_len
            .saturating_add(key.path.len())
            .saturating_add(
                facts
                    .owners
                    .len()
                    .saturating_mul(std::mem::size_of::<TypeScriptOwner>()),
            )
            .saturating_add(facts.export_facts.approx_bytes())
            .saturating_add(phase_two_bytes)
    }

    fn insert(&mut self, key: CacheKey, facts: Rc<FileFacts>) {
        let entry_bytes = Self::entry_bytes(&key, &facts);
        if self.entries.len() >= self.max_entries
            || self.approx_bytes.saturating_add(entry_bytes) > self.max_approx_bytes
        {
            // Correctness-neutral: drop everything and start over.
            self.entries.clear();
            self.approx_bytes = 0;
        }
        // Replacing an existing key double-counts its bytes; the bound is
        // approximate by contract, so the drift is acceptable.
        self.approx_bytes = self.approx_bytes.saturating_add(entry_bytes);
        self.entries.insert(key, facts);
    }
}

impl Default for FileFactsCache {
    fn default() -> Self {
        Self::with_bounds(MAX_ENTRIES, MAX_APPROX_BYTES)
    }
}

thread_local! {
    static FILE_FACTS_CACHE: RefCell<Option<FileFactsCache>> =
        const { RefCell::new(None) };
}

/// Every per-file fact for `(path, source)` under `(workspace_root,
/// alias_map)`, served from the process-lifetime cache when this thread
/// derived the same facts before. A miss runs ONE parse on the guarded
/// large-stack worker (#4101) and stores the combined facts; a worker
/// refusal or failure is NOT cached and returns `Err` so the caller skips
/// the file exactly as before (#10071, replacing the #10044/#10051/#10063
/// caches). Reentrancy or a poisoned cell degrades to an uncached parse.
///
/// The result is `Rc`-wrapped: the cache is thread-local and single-owner
/// per lookup, so a hit is a cheap pointer clone instead of deep-cloning
/// the owners/export/phase-2 vectors for every workspace file on every
/// save (Gemini review on #10078).
pub(crate) fn file_facts_cached(
    relative: &Path,
    source: &str,
    workspace_root: &Path,
    alias_map: Option<&TsAliasMap>,
) -> Result<Rc<FileFacts>, String> {
    let key = file_facts_key(relative, source, workspace_root, alias_map);
    let cached = FILE_FACTS_CACHE.with(|cache| {
        cache.try_borrow_mut().ok().and_then(|mut cache| {
            cache
                .as_mut()
                .and_then(|cache| cache.entries.get(&key).map(Rc::clone))
        })
    });
    if let Some(facts) = cached {
        return Ok(facts);
    }
    let facts = Rc::new(compute_file_facts(
        relative,
        source,
        workspace_root,
        alias_map,
    )?);
    FILE_FACTS_CACHE.with(|cache| {
        if let Ok(mut cache) = cache.try_borrow_mut() {
            let cache = cache.get_or_insert_with(FileFactsCache::default);
            cache.insert(key, Rc::clone(&facts));
        }
    });
    Ok(facts)
}

/// Every per-file fact for `(relative, source)` under `(workspace_root,
/// alias_map)`, computed without consulting or filling any cache. This is the
/// single derivation behind [`file_facts_cached`]; the parallel lookahead
/// ([`super::fact_prefetch`]) runs it on other threads and seeds the result,
/// so a seeded entry is the value a serial miss would have computed.
/// Export and CommonJS edges for workspace importers, without owner or phase-2
/// extraction (#21585). Used for unchanged Yarn bundles whose megabyte-scale
/// owner scan is skipped while the import graph still needs their `require()`
/// and re-export shapes.
pub(crate) fn compute_importer_graph_file_facts(
    relative: &Path,
    source: &str,
    workspace_root: &Path,
    alias_map: Option<&TsAliasMap>,
) -> Result<ModuleExportFacts, String> {
    let worker_root = workspace_root.to_path_buf();
    let worker_alias = alias_map.cloned();
    let overlay = crate::analysis::committed_source::current_overlay();
    parse_on_worker(relative, source, move |relative, source, allocator| {
        let ret = Parser::new(allocator, source, source_type_for(relative)).parse();
        if !ret.errors.is_empty() {
            return ModuleExportFacts::default();
        }
        crate::analysis::committed_source::with_overlay(overlay.clone(), || {
            super::related_tests::module_export_facts(
                relative,
                &ret.program.body,
                source,
                worker_alias.as_ref(),
                worker_root.as_path(),
            )
        })
    })
}

pub(crate) fn compute_file_facts(
    relative: &Path,
    source: &str,
    workspace_root: &Path,
    alias_map: Option<&TsAliasMap>,
) -> Result<FileFacts, String> {
    // Parse on the guarded large-stack worker (#4101): the recursive
    // oxc parser must not run on the caller's stack, and an over-budget
    // source is refused exactly like a parse error. The single closure
    // fills every fact from this one parse.
    let worker_root = workspace_root.to_path_buf();
    let worker_alias = alias_map.cloned();
    parse_on_worker(relative, source, move |relative, source, allocator| {
        let ret = Parser::new(allocator, source, source_type_for(relative)).parse();
        let parse_error = if ret.errors.is_empty() {
            None
        } else {
            // Same disclosure string `parse_error_reason` produces, so the
            // parse-limit output is byte-identical to the previous
            // dedicated parse-error pass.
            Some(format!(
                "{} parser error(s): {}",
                ret.errors.len(),
                ret.errors[0]
            ))
        };
        let mut facts = FileFacts {
            parse_error,
            owners: Vec::new(),
            export_facts: ModuleExportFacts::default(),
            phase_two: PhaseTwoFacts::default(),
        };
        if facts.parse_error.is_some() {
            // Parse-error files cache default facts, matching each
            // consumer's previous parse-error contract.
            return facts;
        }
        let (owners, outbound_calls) = owners_from_program(&ret.program, relative, source);
        facts.owners = owners;
        facts.export_facts = super::related_tests::module_export_facts(
            relative,
            &ret.program.body,
            source,
            worker_alias.as_ref(),
            worker_root.as_path(),
        );
        facts.export_facts.outbound_calls = outbound_calls;
        facts.phase_two = phase_two_facts_from_program(&ret.program, source);
        facts
    })
}

/// The result of `extract_tests_with_expansion` for one test file.
pub(crate) type TestExtraction = (
    Vec<super::types::TypeScriptTest>,
    Option<super::types::TypeScriptConditionalCreditGap>,
    Option<super::suite_factory::SuiteFactoryExpansion>,
);

struct TestExtractionCache {
    entries: HashMap<CacheKey, Rc<TestExtraction>>,
    approx_bytes: usize,
    max_entries: usize,
    max_approx_bytes: usize,
}

/// Approximate heap bytes of a `Vec<String>`: the handles plus their text.
fn strings_bytes(strings: &[String]) -> usize {
    strings
        .iter()
        .map(|text| text.len().saturating_add(std::mem::size_of::<String>()))
        .sum()
}

/// Approximate retained bytes of one extracted test, without the file-wide
/// lists its tests share; `shared_bytes` counts each of those once.
fn test_bytes(test: &super::types::TypeScriptTest) -> usize {
    std::mem::size_of::<super::types::TypeScriptTest>()
        .saturating_add(test.name.len())
        .saturating_add(test.local_name.len())
        .saturating_add(test.body_text.len())
        .saturating_add(test.reach_body_text.as_ref().map_or(0, String::len))
        .saturating_add(test.file.as_os_str().len())
        .saturating_add(strings_bytes(&test.describe_names))
        .saturating_add(strings_bytes(&test.setup_hook_bodies))
        .saturating_add(test.assertions.len().saturating_mul(
            std::mem::size_of::<super::types::TypeScriptAssertion>().saturating_add(96),
        ))
}

/// Approximate retained bytes of the file-wide lists (imports, mocks,
/// helpers, scope bindings) the tests of one file share. Each distinct list is
/// counted once however many tests hold it.
fn shared_bytes(tests: &[super::types::TypeScriptTest]) -> usize {
    use super::types::{Shared, TypeScriptImport, TypeScriptScopeBinding};
    use std::collections::HashSet;

    // Elements own further strings; a flat 96 bytes each keeps the estimate
    // on the safe (large) side without walking their fields.
    fn elements<T: Clone>(list: &Shared<T>, seen: &mut HashSet<usize>, each: usize) -> usize {
        if list.is_empty() || !seen.insert(list.identity() as usize) {
            return 0;
        }
        list.len().saturating_mul(each.saturating_add(96))
    }
    let mut seen = HashSet::new();
    let mut total = 0usize;
    for test in tests {
        total = total.saturating_add(elements(
            &test.mocks_in_file,
            &mut seen,
            std::mem::size_of::<super::types::TypeScriptMockRegistration>(),
        ));
        for list in [
            &test.type_only_import_locals,
            &test.unstable_member_roots_in_file,
            &test.stable_static_class_imports,
            &test.identity_helpers_in_file,
            &test.written_locals_in_file,
            &test.member_replacements_in_file,
            &test.function_replacements_in_file,
            &test.harmless_spies_in_file,
            &test.dynamic_load_specifiers_in_file,
        ] {
            total = total.saturating_add(elements(list, &mut seen, std::mem::size_of::<String>()));
        }
        for list in [
            &test.default_member_only_locals_in_file,
            &test.mock_factories_in_file,
            &test.mock_spread_sources_in_file,
        ] {
            total =
                total.saturating_add(elements(list, &mut seen, 2 * std::mem::size_of::<String>()));
        }
        total = total.saturating_add(elements(
            &test.imports_in_file,
            &mut seen,
            std::mem::size_of::<TypeScriptImport>(),
        ));
        total = total.saturating_add(elements(
            &test.scope_bindings,
            &mut seen,
            std::mem::size_of::<TypeScriptScopeBinding>(),
        ));
    }
    total
}

impl TestExtractionCache {
    fn with_bounds(max_entries: usize, max_approx_bytes: usize) -> Self {
        Self {
            entries: HashMap::new(),
            approx_bytes: 0,
            max_entries,
            max_approx_bytes,
        }
    }

    fn entry_bytes(key: &CacheKey, extraction: &TestExtraction) -> usize {
        let tests_bytes: usize = extraction
            .0
            .iter()
            .map(test_bytes)
            .sum::<usize>()
            .saturating_add(shared_bytes(&extraction.0));
        let expansion_bytes = extraction
            .2
            .as_ref()
            .map_or(0, |expansion| expansion.source.len());
        key.source_len
            .saturating_add(key.path.len())
            .saturating_add(tests_bytes)
            .saturating_add(expansion_bytes)
    }

    /// Stores `extraction` unless it alone exceeds the byte bound; an entry
    /// that cannot fit is served uncached rather than retained past the bound.
    fn insert(&mut self, key: CacheKey, extraction: Rc<TestExtraction>) {
        let entry_bytes = Self::entry_bytes(&key, &extraction);
        if entry_bytes > self.max_approx_bytes {
            return;
        }
        if self.entries.len() >= self.max_entries
            || self.approx_bytes.saturating_add(entry_bytes) > self.max_approx_bytes
        {
            // Correctness-neutral: drop everything and start over.
            self.entries.clear();
            self.approx_bytes = 0;
        }
        self.approx_bytes = self.approx_bytes.saturating_add(entry_bytes);
        self.entries.insert(key, extraction);
    }
}

thread_local! {
    static TEST_EXTRACTION_CACHE: RefCell<Option<TestExtractionCache>> =
        const { RefCell::new(None) };
}

/// `extract_tests_with_expansion(relative, source)`, served from a
/// process-lifetime cache keyed by normalized path, source length and a
/// 128-bit content fingerprint (#10017). The extraction reads only its
/// arguments, so a byte change misses and re-extracts; callers must still
/// run filesystem-dependent steps (committed-snapshot promotion) on a clone
/// of the returned tests. A reentrant or poisoned cell degrades to an
/// uncached extraction. Test extraction costs about 4 s/MB in a debug build,
/// which an unchanged test file used to pay again on every LSP save.
#[cfg(test)]
pub(crate) fn test_extraction_cached(relative: &Path, source: &str) -> Rc<TestExtraction> {
    test_extraction_cached_disclosing(relative, source).0
}

/// [`test_extraction_cached`] that also returns the typed worker-failure
/// reason when the parse worker could not extract (#11132). The empty result
/// a failure serves reads as "this file registers no tests", which would
/// silently turn a related test into a false `no_static_path`; the caller
/// owns turning the reason into a disclosed extraction gap.
pub(crate) fn test_extraction_cached_disclosing(
    relative: &Path,
    source: &str,
) -> (Rc<TestExtraction>, Option<String>) {
    test_extraction_cached_with_failure(relative, source, || {
        super::tests_extract::try_extract_tests_with_expansion(relative, source)
    })
}

/// [`test_extraction_cached`] with the extractor injected, so a test can
/// force the worker-failure path that cannot be provoked from outside.
#[cfg(test)]
fn test_extraction_cached_with(
    relative: &Path,
    source: &str,
    extract: impl FnOnce() -> Result<TestExtraction, String>,
) -> Rc<TestExtraction> {
    test_extraction_cached_with_failure(relative, source, extract).0
}

fn test_extraction_cached_with_failure(
    relative: &Path,
    source: &str,
    extract: impl FnOnce() -> Result<TestExtraction, String>,
) -> (Rc<TestExtraction>, Option<String>) {
    let key = test_extraction_key(relative, source);
    let cached = TEST_EXTRACTION_CACHE.with(|cache| {
        cache.try_borrow_mut().ok().and_then(|cache| {
            cache
                .as_ref()
                .and_then(|cache| cache.entries.get(&key).map(Rc::clone))
        })
    });
    if let Some(extraction) = cached {
        return (extraction, None);
    }
    // A worker failure is environmental, not a function of the bytes: serve
    // the empty result this call but never store it, and report the reason.
    let extraction = match extract() {
        Ok(extraction) => Rc::new(extraction),
        Err(reason) => return (Rc::new((Vec::new(), None, None)), Some(reason)),
    };
    TEST_EXTRACTION_CACHE.with(|cache| {
        if let Ok(mut cache) = cache.try_borrow_mut() {
            let cache = cache.get_or_insert_with(|| {
                TestExtractionCache::with_bounds(MAX_ENTRIES, MAX_APPROX_BYTES)
            });
            cache.insert(key, Rc::clone(&extraction));
        }
    });
    (extraction, None)
}

/// Seed the process-lifetime facts cache with `facts` for
/// `(relative, source)` under `(workspace_root, alias_map)` without parsing.
/// The persistent per-file fact store (#10725) calls this after a disk hit so
/// the unchanged loop body below serves memory; the key is computed exactly
/// as `file_facts_cached` computes it, so a later in-process lookup for the
/// same inputs is a hit.
pub(crate) fn seed_file_facts(
    relative: &Path,
    source: &str,
    workspace_root: &Path,
    alias_map: Option<&TsAliasMap>,
    facts: Rc<FileFacts>,
) {
    let key = file_facts_key(relative, source, workspace_root, alias_map);
    FILE_FACTS_CACHE.with(|cache| {
        if let Ok(mut cache) = cache.try_borrow_mut() {
            let cache = cache.get_or_insert_with(FileFactsCache::default);
            cache.insert(key, facts);
        }
    });
}

/// Seed the test-extraction cache with `extraction` for `(relative, source)`
/// without extracting. The persistent per-file fact store (#10725) calls this
/// after a disk hit; the key is computed exactly as
/// `test_extraction_cached_with` computes it.
pub(crate) fn seed_test_extraction(relative: &Path, source: &str, extraction: Rc<TestExtraction>) {
    let key = test_extraction_key(relative, source);
    TEST_EXTRACTION_CACHE.with(|cache| {
        if let Ok(mut cache) = cache.try_borrow_mut() {
            let cache = cache.get_or_insert_with(|| {
                TestExtractionCache::with_bounds(MAX_ENTRIES, MAX_APPROX_BYTES)
            });
            cache.insert(key, extraction);
        }
    });
}

/// The one key `file_facts_cached`, `seed_file_facts` and
/// `file_facts_in_memory` share, so a seed always matches a later lookup.
fn file_facts_key(
    relative: &Path,
    source: &str,
    workspace_root: &Path,
    alias_map: Option<&TsAliasMap>,
) -> CacheKey {
    let path = normalized_path(relative);
    let alias_digest = alias_map.map_or((0, 0), TsAliasMap::cache_digest);
    CacheKey {
        fingerprint: facts_fingerprint(workspace_root, alias_digest, &path, source),
        source_len: source.len(),
        path,
    }
}

/// The one key the test-extraction lookup, seed and probe share.
fn test_extraction_key(relative: &Path, source: &str) -> CacheKey {
    // Lossless path identity, not `normalized_path`: the extracted tests store
    // `relative` as their `file`, and a Unix filename may contain a literal
    // backslash that normalization would fold into a directory separator.
    let path = relative.to_string_lossy().into_owned();
    CacheKey {
        fingerprint: facts_fingerprint(Path::new(""), (0, 0), &path, source),
        source_len: source.len(),
        path,
    }
}

/// Whether the process-lifetime facts cache already holds `(relative,
/// source)`, so the persistent store need not be read (an LSP refresh).
pub(crate) fn file_facts_in_memory(
    relative: &Path,
    source: &str,
    workspace_root: &Path,
    alias_map: Option<&TsAliasMap>,
) -> bool {
    let key = file_facts_key(relative, source, workspace_root, alias_map);
    FILE_FACTS_CACHE.with(|cache| {
        cache.try_borrow().ok().is_some_and(|cache| {
            cache
                .as_ref()
                .is_some_and(|cache| cache.entries.contains_key(&key))
        })
    })
}

/// Whether the test-extraction cache holds `(relative, source)`. A worker
/// failure is served empty but never cached, so this is also how the
/// persistent store tells a real extraction from an environmental empty one.
pub(crate) fn test_extraction_in_memory(relative: &Path, source: &str) -> bool {
    let key = test_extraction_key(relative, source);
    TEST_EXTRACTION_CACHE.with(|cache| {
        cache.try_borrow().ok().is_some_and(|cache| {
            cache
                .as_ref()
                .is_some_and(|cache| cache.entries.contains_key(&key))
        })
    })
}

/// Drop both process-lifetime extraction caches (tests only). The persistent
/// store (#10725) tests exercise the disk layer between runs, so every
/// scenario starts without in-memory facts.
#[cfg(test)]
pub(crate) fn reset_caches_for_test() {
    FILE_FACTS_CACHE.with(|cache| *cache.borrow_mut() = None);
    TEST_EXTRACTION_CACHE.with(|cache| *cache.borrow_mut() = None);
}

/// Number of entries in the test-extraction cache (tests only).
#[cfg(test)]
fn test_extraction_cache_len() -> usize {
    TEST_EXTRACTION_CACHE.with(|cache| {
        cache
            .borrow()
            .as_ref()
            .map_or(0, |cache| cache.entries.len())
    })
}

/// Export facts for `(path, source)` under `(workspace_root, alias_map)`,
/// served from the combined process-lifetime facts cache (#10071, replacing
/// the #10063 export-facts cache). Worker refusal, failure, or a parser error
/// returns `None`: unavailable facts are not evidence of an empty export set.
pub(crate) fn export_facts_cached(
    relative: &Path,
    source: &str,
    workspace_root: &Path,
    alias_map: Option<&TsAliasMap>,
) -> Option<ModuleExportFacts> {
    file_facts_cached(relative, source, workspace_root, alias_map)
        .ok()
        .filter(|facts| facts.parse_error.is_none())
        .map(|facts| facts.export_facts.clone())
}

/// Phase-2 facts for `(path, source)` under `(workspace_root, alias_map)`,
/// served from the combined process-lifetime facts cache (#10071, replacing
/// the #10051 phase-two cache). Worker refusal or failure degrades to
/// `None` (uncached, degrading every consumer to "no facts" exactly as
/// before).
pub(crate) fn phase_two_facts_cached(
    relative: &Path,
    source: &str,
    workspace_root: &Path,
    alias_map: Option<&TsAliasMap>,
) -> Option<PhaseTwoFacts> {
    file_facts_cached(relative, source, workspace_root, alias_map)
        .map(|facts| facts.phase_two.clone())
        .ok()
}

#[cfg(test)]
mod tests;

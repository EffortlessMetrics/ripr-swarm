#[cfg(test)]
mod bounded_batch_tests;
#[cfg(test)]
mod incremental_edit_tests;

use super::super::syntax::{LexicalRustSyntaxAdapter, RaRustSyntaxAdapter, RustSyntaxAdapter};
use super::model::{RustIndex, WorkspaceRootAuthority};
use super::process_memo::{ProcessFactMemo, process_fact_memo};
use crate::analysis::cancellation::{self, WorkerError};
use crate::analysis::seam_cache::{
    CacheLoad, FileFactCacheStats, FilesContentHashBuilder, KnownFilePaths, RepoFileFactCache,
    RepoFileFactCacheKey, claim_base_untrusted_reason_emission,
};
use rayon::prelude::*;
use std::path::{Path, PathBuf};

/// Files parsed per parallel batch. Each worker installs the owning request's
/// cancellation token and checks before and after its file, so queued work can
/// stop without parsing the rest of a batch. One parser call remains cooperative,
/// not preemptible; callers must still enforce file/closure admission limits.
const PARSE_BATCH_FILES: usize = 64;

pub fn build_index(root: &Path, files: &[PathBuf]) -> Result<RustIndex, String> {
    build_index_with_adapters(root, files, &RaRustSyntaxAdapter, &LexicalRustSyntaxAdapter)
}

pub(crate) struct CachedRustIndex {
    pub(crate) index: RustIndex,
    pub(crate) file_fact_cache: FileFactCacheStats,
    /// `(path, content digest)` of every file this build parsed or looked
    /// up, folded in input order with [`FilesContentHashBuilder`]. For
    /// path-sorted input it equals the workspace `files_content_hash` of
    /// the same bytes, so a caller holding a key from an earlier read can
    /// detect that a file changed before this build read it (#4996).
    pub(crate) files_content_hash: String,
    /// The index as parsed, before any post-parse pass, kept by
    /// `build_extensible_analysis_index_from_loaded_files` so a later
    /// extension post-processes parsed facts once instead of rerunning the
    /// passes over their own output (#21723). `None` for every other production build,
    /// and once a reuse has consumed or discarded it.
    pub(crate) unprocessed: Option<Box<RustIndex>>,
}

/// Whether a cached build names which misses replaced an entry this build
/// could have served (`FileFactCacheStats::invalidated_files`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum MissAttribution {
    /// Read every cached entry once, at the first miss, to name the
    /// invalidated files. For callers that report them.
    Named,
    /// Skip that read. Its cost grows with the whole cache directory, not
    /// with the build, so an edit-loop rerun with one miss decoded every
    /// entry ripr ever stored; callers that discard the stats skip it.
    Skipped,
}

pub(crate) fn build_index_from_loaded_files_with_cache(
    root: &Path,
    files: &[(PathBuf, Vec<u8>)],
    attribution: MissAttribution,
) -> Result<CachedRustIndex, String> {
    build_index_from_loaded_files_with_cache_and_adapters(
        root,
        files,
        &RaRustSyntaxAdapter,
        &LexicalRustSyntaxAdapter,
        attribution,
    )
}

/// Run a loaded-source fixture through the analysis phases with a private cache,
/// independent of both the caller's cache directory and any enabled process memo.
#[cfg(test)]
pub(super) fn build_fixture_index(
    root: &Path,
    files: &[(PathBuf, Vec<u8>)],
) -> Result<RustIndex, String> {
    let cache = RepoFileFactCache::at_dir(root.join("cache"));
    let cached = build_index_with_file_fact_cache_batches(
        root,
        files.chunks(PARSE_BATCH_FILES).map(Ok),
        &RaRustSyntaxAdapter,
        &LexicalRustSyntaxAdapter,
        &cache,
        None,
        KnownFilePaths::default,
        None,
    )?;
    Ok(super::post_process_cached_index(cached, root, &[])?.index)
}

fn build_index_from_loaded_files_with_cache_and_adapters(
    root: &Path,
    files: &[(PathBuf, Vec<u8>)],
    adapter: &(dyn RustSyntaxAdapter + Send + Sync),
    fallback: &(dyn RustSyntaxAdapter + Send + Sync),
    attribution: MissAttribution,
) -> Result<CachedRustIndex, String> {
    let cache = RepoFileFactCache::at(root);
    build_index_with_file_fact_cache(
        root,
        files,
        adapter,
        fallback,
        &cache,
        || match attribution {
            MissAttribution::Named => cache.known_file_paths(),
            MissAttribution::Skipped => KnownFilePaths::default(),
        },
    )
}

/// Extend an existing cached-parse index with more loaded files (#8547):
/// parses only `files` through the same file-fact cache and inserts their
/// facts into `index`, then recomputes the root-level index metadata exactly
/// as a fresh whole build does. The caller re-runs the shared post-parse
/// phases, so the result equals a fresh build over the union file set
/// without re-decoding or re-parsing the files already indexed.
///
/// The extras are parsed raw (no include resolution, resource edges or
/// root-level metadata of their own): every one of those is recomputed over
/// the merged index below, so an extras-only finish was discarded work, and
/// the extras' function identities reach the merged resolution unrebased,
/// exactly as in a fresh build.
///
/// The returned flag is `false` when the merged include resolution changed
/// the include view the retained files were composed against (see
/// [`super::includes::RetainedIncludeView`]); the index is then not known
/// to equal a fresh build and the caller must discard it.
pub(crate) fn extend_index_from_loaded_files_with_cache(
    index: &mut RustIndex,
    root: &Path,
    files: &[(PathBuf, Vec<u8>)],
) -> Result<(FileFactCacheStats, bool), String> {
    let cache = RepoFileFactCache::at(root);
    let (extra_index, stats, _) = parse_cached_file_batches(
        root,
        files.chunks(PARSE_BATCH_FILES).map(Ok),
        &RaRustSyntaxAdapter,
        &LexicalRustSyntaxAdapter,
        &cache,
        process_fact_memo(),
        KnownFilePaths::default,
        None,
    )?;
    let paths: Vec<PathBuf> = extra_index
        .files()
        .iter()
        .map(|(path, _)| path.clone())
        .collect();
    // The include view the retained files were composed against.
    let retained_includes = super::includes::RetainedIncludeView::capture(index);
    for path in paths.iter().cloned() {
        if let Some(facts) = extra_index.owned_file(&path) {
            index.remove_file(&path);
            index.insert_file(path, facts, true);
        }
    }
    index
        .non_utf8_sources
        .extend(extra_index.non_utf8_sources.iter().cloned());
    super::includes::resolve_repository_local_includes(root, index);
    let added: std::collections::BTreeSet<&Path> = paths.iter().map(PathBuf::as_path).collect();
    let includes_exact = retained_includes.preserved(index, &added);
    super::resource_dependencies::attach_resource_dependencies(root, index);
    index.workspace_authority = Some(WorkspaceRootAuthority::from_sources(
        root,
        index
            .files()
            .iter()
            .map(|(path, facts)| (path, facts.data().source.as_ref())),
    ));
    index.package_names = manifest_package_names(root);
    let members = workspace_members(root);
    index.macro_owned_crates = macro_owned_crates(root, index, &members);
    index.workspace_crates = workspace_member_crates(index, &members);
    // Admitted packages bring their own manifest-named roots (#10298).
    index.declared_crate_roots = crate::analysis::workspace::declared_crate_roots_for_files(
        root,
        index.files.keys().map(PathBuf::as_path),
    );
    index.workspace_member_dirs = absolute_member_dirs(root);
    index.drop_in_manifests = super::drop_in::DropInManifests::new(root);
    index.member_crates = super::member_crates::MemberCrates::new(root);
    Ok((stats, includes_exact))
}

/// Streaming variant of [`build_index_from_loaded_files_with_cache`]
/// (issue #4996): builds the same index from on-demand per-file reads
/// instead of a caller-retained `&[(PathBuf, Vec<u8>)]` corpus.
///
/// `paths` are consumed in the given order in `PARSE_BATCH_FILES` chunks;
/// each chunk's raw bytes are released before the next chunk is read, so
/// peak live source bytes scale with one batch plus the owned index facts,
/// not the whole corpus. Cache lookup, parallel-parse batching, store, and
/// insert ordering are the loaded-files path's own batch loop, so stats and
/// same-phase error precedence are identical; the reads add one
/// cancellation checkpoint per file.
///
/// One deliberate precedence delta: the loaded path reads every file before
/// parsing any, so a later-file read error beats an earlier-file parse
/// error; here an earlier chunk resolves fully (including parse errors)
/// before a later chunk is read. Both orders fail closed with an error —
/// no consumer branches on which error wins — and ordering within a chunk
/// keeps first-error-in-input-order exactly.
pub(crate) fn build_index_from_paths_with_cache(
    root: &Path,
    paths: &[PathBuf],
    attribution: MissAttribution,
) -> Result<CachedRustIndex, String> {
    build_index_from_paths_with_cache_and_consumed(root, paths, attribution, None)
}

pub(crate) fn build_index_from_paths_with_cache_and_consumed(
    root: &Path,
    paths: &[PathBuf],
    attribution: MissAttribution,
    consumed: Option<&mut crate::analysis::consumed_source::ConsumedRustSources>,
) -> Result<CachedRustIndex, String> {
    build_index_from_paths_with_cache_and_adapters(
        root,
        paths,
        &RaRustSyntaxAdapter,
        &LexicalRustSyntaxAdapter,
        attribution,
        consumed,
    )
}

fn build_index_from_paths_with_cache_and_adapters(
    root: &Path,
    paths: &[PathBuf],
    adapter: &(dyn RustSyntaxAdapter + Send + Sync),
    fallback: &(dyn RustSyntaxAdapter + Send + Sync),
    attribution: MissAttribution,
    mut consumed: Option<&mut crate::analysis::consumed_source::ConsumedRustSources>,
) -> Result<CachedRustIndex, String> {
    let cache = RepoFileFactCache::at(root);
    // Each batch is read only when the shared loop asks for it, so the
    // previous batch's bytes are dropped before the next read.
    let batches = paths
        .chunks(PARSE_BATCH_FILES)
        .map(|chunk| StreamedBatch::read(root, chunk, consumed.as_deref_mut()));
    let index_progress_total = u64::try_from(paths.len()).ok();
    build_index_with_file_fact_cache_batches(
        root,
        batches,
        adapter,
        fallback,
        &cache,
        process_fact_memo(),
        || match attribution {
            MissAttribution::Named => cache.known_file_paths(),
            MissAttribution::Skipped => KnownFilePaths::default(),
        },
        index_progress_total,
    )
}

fn build_index_with_file_fact_cache(
    root: &Path,
    files: &[(PathBuf, Vec<u8>)],
    adapter: &(dyn RustSyntaxAdapter + Send + Sync),
    fallback: &(dyn RustSyntaxAdapter + Send + Sync),
    cache: &RepoFileFactCache,
    load_known_file_paths: impl FnMut() -> KnownFilePaths,
) -> Result<CachedRustIndex, String> {
    let index_progress_total = u64::try_from(files.len()).ok();
    build_index_with_file_fact_cache_batches(
        root,
        files.chunks(PARSE_BATCH_FILES).map(Ok),
        adapter,
        fallback,
        cache,
        process_fact_memo(),
        load_known_file_paths,
        index_progress_total,
    )
}

/// One `PARSE_BATCH_FILES` slice of raw source read from disk. Test builds
/// charge its bytes to the live-source probes until it drops.
struct StreamedBatch {
    files: Vec<(PathBuf, Vec<u8>)>,
    #[cfg(test)]
    _live_bytes: streamed_source_bytes::Charge,
    #[cfg(test)]
    _source_lifetime: crate::analysis::seam_inventory::source_lifetime_probe::Lease,
}

impl StreamedBatch {
    fn read(
        root: &Path,
        chunk: &[PathBuf],
        mut consumed: Option<&mut crate::analysis::consumed_source::ConsumedRustSources>,
    ) -> Result<Self, String> {
        let mut files = Vec::with_capacity(chunk.len());
        #[cfg(test)]
        let mut charge = streamed_source_bytes::Charge::default();
        for file in chunk {
            cancellation::checkpoint()?;
            let bytes = std::fs::read(root.join(file))
                .map_err(|err| format!("read {} failed: {err}", file.display()))?;
            if let Some(consumed) = consumed.as_mut() {
                consumed.record(file, Some(&bytes));
            }
            #[cfg(test)]
            charge.add(bytes.len());
            files.push((file.clone(), bytes));
        }
        Ok(Self {
            #[cfg(test)]
            _source_lifetime: crate::analysis::seam_inventory::source_lifetime_probe::constructed(
                root,
                charge.bytes(),
            ),
            #[cfg(test)]
            _live_bytes: charge,
            files,
        })
    }
}

impl AsRef<[(PathBuf, Vec<u8>)]> for StreamedBatch {
    fn as_ref(&self) -> &[(PathBuf, Vec<u8>)] {
        &self.files
    }
}

/// Shared by the loaded-corpus and streaming paths (#4996): `batches`
/// yields one `PARSE_BATCH_FILES` slice at a time, either borrowed from a
/// loaded corpus or read from disk on demand. A batch read error is the
/// same fail-closed `Err` as a parse error in that batch.
#[expect(
    clippy::too_many_arguments,
    reason = "policy:4996: loaded-corpus and streaming paths share one batch index entry"
)]
fn build_index_with_file_fact_cache_batches<B: AsRef<[(PathBuf, Vec<u8>)]>>(
    root: &Path,
    batches: impl Iterator<Item = Result<B, String>>,
    adapter: &(dyn RustSyntaxAdapter + Send + Sync),
    fallback: &(dyn RustSyntaxAdapter + Send + Sync),
    cache: &RepoFileFactCache,
    memo: Option<&ProcessFactMemo>,
    load_known_file_paths: impl FnMut() -> KnownFilePaths,
    index_progress_total: Option<u64>,
) -> Result<CachedRustIndex, String> {
    let (mut index, stats, files_content_hash) = parse_cached_file_batches(
        root,
        batches,
        adapter,
        fallback,
        cache,
        memo,
        load_known_file_paths,
        index_progress_total,
    )?;
    cancellation::checkpoint()?;
    super::includes::resolve_repository_local_includes(root, &mut index);
    super::resource_dependencies::attach_resource_dependencies(root, &mut index);
    cancellation::checkpoint()?;
    index.workspace_authority = Some(WorkspaceRootAuthority::from_sources(
        root,
        index
            .files()
            .iter()
            .map(|(path, facts)| (path, facts.data().source.as_ref())),
    ));
    cancellation::checkpoint()?;
    index.package_names = manifest_package_names(root);
    index.root_library_name = manifest_library_name(root);
    let members = workspace_members(root);
    index.macro_owned_crates = macro_owned_crates(root, &index, &members);
    index.workspace_crates = workspace_member_crates(&index, &members);
    index.declared_crate_roots = crate::analysis::workspace::declared_crate_roots_for_files(
        root,
        index.files.keys().map(PathBuf::as_path),
    );
    index.workspace_member_dirs = absolute_member_dirs(root);
    index.drop_in_manifests = super::drop_in::DropInManifests::new(root);
    index.member_crates = super::member_crates::MemberCrates::new(root);
    cancellation::checkpoint()?;
    Ok(CachedRustIndex {
        index,
        file_fact_cache: stats,
        files_content_hash,
        unprocessed: None,
    })
}

/// The cached parse of `batches` into a raw index: file facts and non-UTF-8
/// disclosures only, without include resolution, resource edges or any
/// root-level workspace metadata. Shared by the whole build, which finishes
/// the index, and by [`extend_index_from_loaded_files_with_cache`], whose
/// merged index recomputes every finishing step itself.
#[expect(
    clippy::too_many_arguments,
    reason = "policy:4996: loaded-corpus and streaming paths share one batch parse entry"
)]
fn parse_cached_file_batches<B: AsRef<[(PathBuf, Vec<u8>)]>>(
    root: &Path,
    batches: impl Iterator<Item = Result<B, String>>,
    adapter: &(dyn RustSyntaxAdapter + Send + Sync),
    fallback: &(dyn RustSyntaxAdapter + Send + Sync),
    cache: &RepoFileFactCache,
    memo: Option<&ProcessFactMemo>,
    mut load_known_file_paths: impl FnMut() -> KnownFilePaths,
    index_progress_total: Option<u64>,
) -> Result<(RustIndex, FileFactCacheStats, String), String> {
    cancellation::checkpoint()?;
    cache.sweep_stale_temp_files();
    let mut accounting = CacheAccounting::default();
    let batched = insert_cached_file_batches(
        root,
        batches,
        adapter,
        fallback,
        FactCaches { disk: cache, memo },
        &mut load_known_file_paths,
        &mut accounting,
        index_progress_total,
    );
    let CacheAccounting {
        stats,
        first_corrupt_reason,
    } = accounting;
    // Emitted once on every exit after lookup began, before finalization.
    // A complete build reports the whole-corpus count. An aborted build
    // reports the entries found in the batches it admitted: later batches
    // are never looked up, so their entries are not claimed either way.
    emit_corrupt_entries_warning(stats.corrupt_ignored, first_corrupt_reason.as_deref());
    let (index, files_content_hash) = batched?;
    Ok((index, stats, files_content_hash))
}

/// Cache statistics plus the first corrupt-entry reason, owned by the caller
/// so they survive an `Err` from the batch loop.
#[derive(Default)]
struct CacheAccounting {
    stats: FileFactCacheStats,
    // One stderr line per build, not one per file: an unusable cache
    // directory makes every lookup fail the same way, and a line per file
    // buried the analysis output under hundreds of repeats (#4888).
    first_corrupt_reason: Option<String>,
}

fn batch_end_error(stats: &FileFactCacheStats, error: String) -> String {
    stats
        .store_failure_diagnostic()
        .map(|store| format!("{store}; batch ended with: {error}"))
        .unwrap_or(error)
}

/// Where a build looks facts up: the per-process memo first, when enabled,
/// then the on-disk file-fact cache.
#[derive(Clone, Copy)]
struct FactCaches<'a> {
    disk: &'a RepoFileFactCache,
    memo: Option<&'a ProcessFactMemo>,
}

/// Admit, parse, store, and insert one `PARSE_BATCH_FILES` slice at a time
/// (#5029). Cache-hit facts and parsed misses live outside the canonical
/// index only for the current batch; every batch temporary is dropped before
/// the next batch is looked up. The returned index is a prefix-free whole:
/// any error or cancellation returns `Err`, never a partial index.
///
/// Earlier batches' fresh facts may already be stored when a later batch
/// fails. That matches the per-file, non-transactional cache contract: each
/// entry is keyed by its own content and remains a valid future hit.
///
/// Also returns the input-order fold of each file's cache-key digest, so
/// the index and that hash always describe the same bytes.
#[expect(
    clippy::too_many_arguments,
    reason = "policy:4996: batch insert shares cache, memo, and progress authority"
)]
fn insert_cached_file_batches<B: AsRef<[(PathBuf, Vec<u8>)]>>(
    root: &Path,
    batches: impl Iterator<Item = Result<B, String>>,
    adapter: &(dyn RustSyntaxAdapter + Send + Sync),
    fallback: &(dyn RustSyntaxAdapter + Send + Sync),
    caches: FactCaches<'_>,
    load_known_file_paths: &mut impl FnMut() -> KnownFilePaths,
    accounting: &mut CacheAccounting,
    index_progress_total: Option<u64>,
) -> Result<(RustIndex, String), String> {
    let FactCaches { disk: cache, memo } = caches;
    let CacheAccounting {
        stats,
        first_corrupt_reason,
    } = accounting;
    enum Pending {
        /// Facts served by a cache. `remembered` is true when they came from
        /// the process memo, which therefore already holds them.
        Ready {
            facts: Box<super::FileFacts>,
            remembered: bool,
        },
        Parse {
            key: RepoFileFactCacheKey,
        },
    }
    // Only genuine misses need historical paths for invalidation attribution.
    // All-hit, corrupt-only, empty, and already-cancelled builds must not walk
    // and decode the entire cache directory just to discard the inventory.
    // Initialized once, at the first miss.
    let mut known_cached_file_paths: Option<KnownFilePaths> = None;
    let mut index = RustIndex::default();
    let mut content_hash = FilesContentHashBuilder::new();
    let mut indexed_count = 0u64;
    let token = cancellation::current_token();
    let cache_base_answers = crate::analysis::seam_cache::current_cache_base_answer_scope();
    for batch in batches {
        let batch = batch?;
        let batch = batch.as_ref();
        // Phase 1: this batch's cache lookups. Reading, decoding and
        // verifying an entry is most of a warm build, so the lookups run on
        // the rayon workers; the outcomes are then accounted sequentially in
        // input order, exactly as a sequential lookup would.
        cancellation::checkpoint()?;
        // The process memo, when enabled, answers before the disk entry is
        // read: it holds facts only for byte-identical sources (see
        // `process_memo`).
        type Lookup = (RepoFileFactCacheKey, CacheLoad<super::FileFacts>, bool);
        let lookups: Vec<Result<Lookup, String>> = batch
            .par_iter()
            .map(|(file, bytes)| {
                crate::analysis::seam_cache::with_cache_base_answer_scope(
                    &cache_base_answers,
                    || {
                        cancellation::with_optional_token(token.as_ref(), || {
                            cancellation::checkpoint()?;
                            let key = RepoFileFactCacheKey::new(file, bytes);
                            if let Some(facts) = memo.and_then(|memo| memo.lookup(file, bytes)) {
                                return Ok((key, CacheLoad::Hit(facts), true));
                            }
                            let load = cache.load_file_facts_for_path(&key, file);
                            Ok((key, load, false))
                        })
                    },
                )
            })
            .collect();
        let mut pending: Vec<Pending> = Vec::with_capacity(batch.len());
        for ((file, _), lookup) in batch.iter().zip(lookups) {
            cancellation::checkpoint()?;
            let (key, load, remembered) = lookup?;
            // Folded sequentially in input order: the returned hash always
            // describes exactly the bytes this build parsed or looked up.
            content_hash.push_digest(file, key.content_hash());
            match load {
                CacheLoad::Hit(facts) => {
                    if stats.hits == 0 {
                        // #7047: record this build's last use so the
                        // stale-build prune does not evict a hit-only build.
                        cache.note_build_use();
                    }
                    stats.hits += 1;
                    pending.push(Pending::Ready {
                        facts: Box::new(facts),
                        remembered,
                    });
                }
                CacheLoad::Miss => {
                    stats.misses += 1;
                    if known_cached_file_paths
                        .get_or_insert_with(&mut *load_known_file_paths)
                        .contains(file)
                    {
                        stats.invalidated_files.insert(file.clone());
                    }
                    pending.push(Pending::Parse { key });
                }
                CacheLoad::CorruptIgnored { reason } => {
                    stats.corrupt_ignored += 1;
                    first_corrupt_reason.get_or_insert(reason);
                    pending.push(Pending::Parse { key });
                }
            }
        }

        // Phase 2 (parallel): parse only this batch's misses. Each worker
        // installs the owning request's token. Indexed collection preserves
        // input order, and an observed source/worker failure wins in input
        // order before anything from this batch is stored or inserted.
        let parse_positions: Vec<usize> = pending
            .iter()
            .enumerate()
            .filter_map(|(position, entry)| {
                matches!(entry, Pending::Parse { .. }).then_some(position)
            })
            .collect();
        let mut parsed: Vec<Option<super::FileFacts>> = Vec::new();
        parsed.resize_with(batch.len(), || None);
        if !parse_positions.is_empty() {
            cancellation::checkpoint()?;
            let results: Vec<(usize, Result<super::FileFacts, WorkerError>)> = parse_positions
                .par_iter()
                .map(|&position| {
                    let result = cancellation::with_optional_token(token.as_ref(), || {
                        cancellation::checkpoint_typed()?;
                        let (file, bytes) = &batch[position];
                        let facts = summarize_loaded_file(file, bytes, adapter, fallback)
                            .map_err(WorkerError::Failed)?;
                        cancellation::checkpoint_typed()?;
                        Ok(facts)
                    });
                    (position, result)
                })
                .collect();
            // Do not replace an observed failure with a deadline noticed
            // only after joining, nor with a sibling's abort (#6721).
            let batch_error = cancellation::select_batch_error(
                token.as_ref(),
                results
                    .iter()
                    .filter_map(|(_, result)| result.as_ref().err()),
            )
            .or_else(|| cancellation::checkpoint().err());
            if let Some(error) = batch_error {
                // #11205: a deadline or cancellation that lands while this
                // batch is parsing must not discard the files that already
                // finished. Each fact is keyed by its own content and stays
                // a valid future hit, so a retry converges instead of
                // starting cold. An ordinary source failure stores nothing.
                let ordinary_failure = results
                    .iter()
                    .any(|(_, result)| matches!(result, Err(WorkerError::Failed(_))));
                if !ordinary_failure {
                    for (position, result) in results {
                        if let (Ok(facts), Some(Pending::Parse { key })) =
                            (result, pending.get(position))
                        {
                            store_fresh_facts(cache, key, &facts, &batch[position].0, stats);
                        }
                    }
                }
                return Err(batch_end_error(stats, error));
            }
            for (position, result) in results {
                parsed[position] = Some(result.map_err(WorkerError::into_message)?);
            }
        }
        #[cfg(test)]
        uninserted_facts::record(
            pending
                .iter()
                .filter(|entry| matches!(entry, Pending::Ready { .. }))
                .count()
                + parsed.iter().filter(|facts| facts.is_some()).count(),
        );

        // Phase 3 (sequential, input order): store fresh facts, then insert.
        // `pending` and `parsed` are consumed here and dropped at the end of
        // this iteration, before the next batch is admitted.
        //
        // #11205: once an abort is noticed here, the remaining parsed misses
        // are still stored (they are complete and content-keyed) while index
        // insertion stops; the abort is returned after the batch.
        let mut abort: Option<String> = None;
        for (position, entry) in pending.into_iter().enumerate() {
            let (file, bytes) = &batch[position];
            // Recorded on cache hits too, so a warm run discloses the same file.
            if rust_source_text(bytes).not_utf8 {
                index.non_utf8_sources.insert(file.clone());
            }
            let summary = match entry {
                Pending::Ready { facts, remembered } => {
                    if !remembered && let Some(memo) = memo {
                        memo.remember(file, bytes, &facts);
                    }
                    *facts
                }
                Pending::Parse { key } => {
                    let Some(facts) = parsed[position].take() else {
                        return Err(format!(
                            "missing parse result for {}",
                            root.join(file).display()
                        ));
                    };
                    store_fresh_facts(cache, &key, &facts, file, stats);
                    if let Some(memo) = memo {
                        memo.remember(file, bytes, &facts);
                    }
                    facts
                }
            };
            if abort.is_some() {
                continue;
            }
            if let Err(error) = cancellation::checkpoint() {
                abort = Some(error);
                continue;
            }
            insert_file_summary(&mut index, file.clone(), summary);
            if let Some(total) = index_progress_total {
                indexed_count = indexed_count.saturating_add(1);
                let report = indexed_count == 1
                    || indexed_count == total
                    || indexed_count.is_multiple_of(250);
                if report {
                    crate::analysis::workspace_prep_progress::report_indexed_files(
                        indexed_count,
                        total,
                    );
                }
            }
            if let Err(error) = cancellation::checkpoint() {
                abort = Some(error);
            }
        }
        if let Some(error) = abort {
            return Err(batch_end_error(stats, error));
        }
    }
    Ok((index, content_hash.finish()))
}

/// Store one freshly parsed file's facts and count the outcome. The cache is
/// per-file and non-transactional, so a failed store is recorded, not fatal.
fn store_fresh_facts(
    cache: &RepoFileFactCache,
    key: &RepoFileFactCacheKey,
    facts: &super::FileFacts,
    file: &Path,
    stats: &mut FileFactCacheStats,
) {
    match cache.store_file_facts(key, facts) {
        Ok(()) => stats.stores += 1,
        Err(error) => stats.record_store_failure(file.to_path_buf(), error),
    }
}

/// Test-only lifetime instrument for #5029: the most `FileFacts` held
/// outside the canonical index (cache hits plus parsed misses) at the point
/// just before insertion. A builder that stages the whole corpus before
/// inserting reports the corpus size; the bounded builder reports at most
/// one batch.
#[cfg(test)]
#[path = "build/uninserted_facts_tests.rs"]
pub(super) mod uninserted_facts;

/// Test-only live raw-source instrument for #4996: bytes held by
/// [`StreamedBatch`]es that have been read and not yet dropped, with the
/// high-water mark. Batches are read on the calling thread. A builder that
/// reads the whole corpus before parsing reports the corpus size; the
/// streaming builder reports at most one batch.
#[cfg(test)]
#[path = "build/streamed_source_bytes_tests.rs"]
pub(crate) mod streamed_source_bytes;

thread_local! {
    static SECONDARY_PASS: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

/// Set once any build in this process has printed a corrupt-cache warning.
/// Process-global and never reset: a process runs one `check`, so "already
/// printed" is the whole run's state. (A long-lived host would keep
/// suppressing secondary-pass warnings after its first one; secondary passes
/// exist only for `check`'s follow-up routes.)
static CORRUPT_WARNING_EMITTED: std::sync::atomic::AtomicBool =
    std::sync::atomic::AtomicBool::new(false);

/// Marks the calling thread's cache-backed builds as a secondary pass: the
/// repair and stub route computations behind `check`'s follow-up routes
/// (#11976), whose bounded and diff-scoped inventories re-read cache entries
/// the analysis build already looked up. While held, once any corrupt-cache
/// warning has printed in the process, ANY later warning from a secondary
/// pass is suppressed, even one for different entries or with a different
/// count or reason. The warning is a stderr-only advisory, so the analysis
/// build's report stands for the run. A secondary pass that meets the first
/// corruption of the process still reports it. Guards nest and restore the
/// prior state on drop.
#[must_use = "the secondary-pass marker ends when the guard is dropped"]
pub(crate) struct SecondaryPassGuard(bool);

impl SecondaryPassGuard {
    pub(crate) fn enter() -> Self {
        Self(SECONDARY_PASS.with(|flag| flag.replace(true)))
    }

    pub(crate) fn active() -> bool {
        SECONDARY_PASS.with(|flag| flag.get())
    }
}

impl Drop for SecondaryPassGuard {
    fn drop(&mut self) {
        SECONDARY_PASS.with(|flag| flag.set(self.0));
    }
}

/// Whether a build's corrupt-cache warning would only repeat an earlier one:
/// true only for a secondary pass after a warning was already printed.
fn repeats_earlier_warning(secondary_pass: bool, already_emitted: bool) -> bool {
    secondary_pass && already_emitted
}

fn emit_corrupt_entries_warning(count: usize, first_reason: Option<&str>) {
    if let Some(reason) = first_reason {
        // #12432: the run-stable base-class reasons (tracked cache dir, base
        // Git could not confirm) are byte-identical in every build of a run,
        // so each distinct base reports once instead of once per build;
        // ordinary per-entry reasons never reach the guard and keep the
        // per-build count+first-reason line.
        let repeat = repeats_earlier_warning(
            SECONDARY_PASS.with(std::cell::Cell::get),
            CORRUPT_WARNING_EMITTED.load(std::sync::atomic::Ordering::Relaxed),
        );
        if !repeat && claim_base_untrusted_reason_emission(reason) {
            CORRUPT_WARNING_EMITTED.store(true, std::sync::atomic::Ordering::Relaxed);
            eprintln!("{}", corrupt_entries_warning(count, reason));
        }
    }
}

/// The build's single corrupt-cache-entry warning. A lone entry keeps the
/// message it always had; several name the count and the first reason.
fn corrupt_entries_warning(count: usize, first_reason: &str) -> String {
    if count == 1 {
        format!("ripr: repo file fact cache entry ignored ({first_reason})")
    } else {
        format!("ripr: {count} repo file fact cache entries ignored; first: ({first_reason})")
    }
}

fn build_index_with_adapters(
    root: &Path,
    files: &[PathBuf],
    adapter: &(dyn RustSyntaxAdapter + Send + Sync),
    fallback: &(dyn RustSyntaxAdapter + Send + Sync),
) -> Result<RustIndex, String> {
    let mut index = RustIndex::default();
    let token = cancellation::current_token();
    for batch in files.chunks(PARSE_BATCH_FILES) {
        cancellation::checkpoint()?;
        // Read + parse run on rayon workers; every file is independent.
        // `collect` on an indexed parallel iterator preserves input order,
        // so `results[i]` corresponds to `batch[i]`.
        let results: Vec<Result<(PathBuf, super::FileFacts, bool), WorkerError>> = batch
            .par_iter()
            .map(|file| {
                cancellation::with_optional_token(token.as_ref(), || {
                    cancellation::checkpoint_typed()?;
                    let full = root.join(file);
                    let bytes = std::fs::read(&full).map_err(|err| {
                        WorkerError::Failed(format!("failed to read {}: {err}", full.display()))
                    })?;
                    cancellation::checkpoint_typed()?;
                    let summary = summarize_loaded_file(file, &bytes, adapter, fallback)
                        .map_err(WorkerError::Failed)?;
                    cancellation::checkpoint_typed()?;
                    Ok((file.clone(), summary, rust_source_text(&bytes).not_utf8))
                })
            })
            .collect();
        // The first ordinary failure in input order wins over a sibling's
        // abort (#6721); with none, the first abort in input order.
        if let Some(error) = cancellation::select_batch_error(
            token.as_ref(),
            results.iter().filter_map(|result| result.as_ref().err()),
        ) {
            return Err(error);
        }
        cancellation::checkpoint()?;
        // Insert sequentially in original input order: `RustIndex.tests`
        // and `RustIndex.functions` are extended per file, so this drain
        // reproduces the sequential loop byte-for-byte — the first error
        // in input order wins and the per-iteration checkpoint ordering
        // (error first, then checkpoint) is unchanged.
        for result in results {
            let (file, summary, not_utf8) = result.map_err(WorkerError::into_message)?;
            if not_utf8 {
                index.non_utf8_sources.insert(file.clone());
            }
            cancellation::checkpoint()?;
            insert_file_summary(&mut index, file, summary);
            cancellation::checkpoint()?;
        }
    }
    cancellation::checkpoint()?;
    super::includes::resolve_repository_local_includes(root, &mut index);
    super::resource_dependencies::attach_resource_dependencies(root, &mut index);
    cancellation::checkpoint()?;
    index.workspace_authority = Some(WorkspaceRootAuthority::from_sources(
        root,
        index
            .files()
            .iter()
            .map(|(path, facts)| (path, facts.data().source.as_ref())),
    ));
    cancellation::checkpoint()?;
    index.package_names = manifest_package_names(root);
    index.root_library_name = manifest_library_name(root);
    let members = workspace_members(root);
    index.macro_owned_crates = macro_owned_crates(root, &index, &members);
    index.workspace_crates = workspace_member_crates(&index, &members);
    index.declared_crate_roots = crate::analysis::workspace::declared_crate_roots_for_files(
        root,
        index.files.keys().map(PathBuf::as_path),
    );
    index.workspace_member_dirs = absolute_member_dirs(root);
    index.drop_in_manifests = super::drop_in::DropInManifests::new(root);
    index.member_crates = super::member_crates::MemberCrates::new(root);
    cancellation::checkpoint()?;
    Ok(index)
}

/// The crate names of the analyzed root manifest: the `[lib] name` target
/// when the manifest declares one, else the `[package] name`. Cargo resolves
/// an import root by extern crate name, so with `[lib] name = "svlib"` a
/// test's `use sv::...` names a dependency keyed `sv`, never this package
/// (#20017): the package name joins only when it is the library's name. Root
/// manifest only: a member crate's import of another member's owner is
/// admitted per test and owner by `MemberCrates`, which reads the member
/// manifests (RIPR-SPEC-0197 rule 5). Each name is stored in BOTH spellings —
/// raw and crate-identifier form (#3731 review F23: hyphens normalize to
/// underscores in crate identifiers, so a package named `foo-bar` is
/// imported as `foo_bar`, and integration tests import the `[lib]`
/// target, whose name may differ from the package name) — so the
/// import gate admits an import through any of the crate's own
/// identifiers. A missing or unparseable manifest yields an empty set,
/// never an error: the gate only ever under-credits.
fn manifest_package_names(root: &Path) -> std::collections::BTreeSet<String> {
    let mut names = std::collections::BTreeSet::new();
    let Ok(text) = crate::bounded_input::read_metadata_toml(root.join("Cargo.toml")) else {
        return names;
    };
    // A manifest is a TOML document (a table), not a standalone value:
    // `toml::Value::from_str` would reject the `[package]` header.
    let Ok(value) = text.parse::<toml::Table>() else {
        return names;
    };
    let mut insert = |name: &str| {
        names.insert(name.to_string());
        names.insert(name.replace('-', "_"));
    };
    let package = value
        .get("package")
        .and_then(|package| package.get("name"))
        .and_then(toml::Value::as_str);
    let lib = value
        .get("lib")
        .and_then(|lib| lib.get("name"))
        .and_then(toml::Value::as_str);
    match (package, lib) {
        (Some(package), Some(lib)) => {
            insert(lib);
            if package.replace('-', "_") == lib.replace('-', "_") {
                insert(package);
            }
        }
        (Some(name), None) | (None, Some(name)) => insert(name),
        (None, None) => {}
    }
    names
}

/// The identifier integration tests of the root package import its library
/// as (#8999): `[lib] name` when set, else the package name, hyphens folded to
/// underscores. `None` when the manifest is missing, unparseable, declares no
/// package, or moves the library root (`[lib] path` other than `src/lib.rs`),
/// so every consumer under-credits.
pub(in crate::analysis) fn manifest_library_name(root: &Path) -> Option<String> {
    let text = crate::bounded_input::read_metadata_toml(root.join("Cargo.toml")).ok()?;
    let value = text.parse::<toml::Table>().ok()?;
    let package = value
        .get("package")
        .and_then(|package| package.get("name"))
        .and_then(toml::Value::as_str)?;
    let lib = value.get("lib");
    if let Some(path) = lib
        .and_then(|lib| lib.get("path"))
        .and_then(toml::Value::as_str)
        && path != "src/lib.rs"
    {
        return None;
    }
    let name = lib
        .and_then(|lib| lib.get("name"))
        .and_then(toml::Value::as_str)
        .unwrap_or(package);
    Some(name.replace('-', "_"))
}

/// A `[workspace] members` directory and the crate names of its manifest.
type WorkspaceMember = (PathBuf, std::collections::BTreeSet<String>);

/// Every workspace member with its crate names, each manifest read once for
/// all the questions one index build asks. Manifests are independent files,
/// so they are read on the rayon pool, under the caller's committed-source
/// overlay.
fn workspace_members(root: &Path) -> Vec<WorkspaceMember> {
    let overlay = crate::analysis::committed_source::current_overlay();
    workspace_member_directories(root)
        .into_par_iter()
        .map(|directory| {
            let crates = crate::analysis::committed_source::with_overlay(overlay.clone(), || {
                manifest_package_names(&root.join(&directory))
            });
            (directory, crates)
        })
        .collect()
}

/// `index.package_names` plus every `[workspace] members` crate (literal
/// paths and trailing `/*` globs, minus `exclude`) that has an indexed file.
/// A member whose files are not indexed stays foreign: its macro
/// definitions were not scanned.
fn macro_owned_crates(
    root: &Path,
    index: &RustIndex,
    members: &[WorkspaceMember],
) -> std::collections::BTreeSet<String> {
    let mut names = index.package_names.clone();
    for (directory, crates) in members {
        if !index.files().iter().any(|(path, _)| {
            let path = path.strip_prefix(root).unwrap_or(path);
            path.strip_prefix("./")
                .unwrap_or(path)
                .starts_with(directory)
        }) {
            continue;
        }
        names.extend(crates.iter().cloned());
    }
    names
}

/// `index.package_names` plus every `[workspace] members` crate whether or
/// not a file of it is indexed: a Draft/Fast diff index holds the changed
/// packages and their dependents, not a dependency such as the member that
/// declares a trait the changed code implements (#10061).
fn workspace_member_crates(
    index: &RustIndex,
    members: &[WorkspaceMember],
) -> std::collections::BTreeSet<String> {
    let mut names = index.package_names.clone();
    for (_, crates) in members {
        names.extend(crates.iter().cloned());
    }
    names
}

/// The `[workspace] members` entries that can name a directory outside
/// `root` (`../shared`, an absolute path), joined onto `root`. Workspace
/// discovery walks only below the root, so nothing in these directories is
/// part of the corpus content hash (#15040). The check is lexical: an entry
/// such as `a/../b` is reported although it stays below the root, which only
/// adds an input to the identity that covers these directories.
pub(crate) fn out_of_root_member_dirs(root: &Path) -> Vec<PathBuf> {
    workspace_member_directories(root)
        .into_iter()
        .filter(|directory| {
            directory.has_root()
                || directory.components().any(|component| {
                    matches!(
                        component,
                        std::path::Component::ParentDir | std::path::Component::Prefix(_)
                    )
                })
        })
        .map(|directory| root.join(directory))
        .collect()
}

/// [`workspace_member_directories`] joined onto `root`.
fn absolute_member_dirs(root: &Path) -> Vec<PathBuf> {
    workspace_member_directories(root)
        .into_iter()
        .map(|directory| root.join(directory))
        .collect()
}

/// The `[workspace] members` directories (literal paths and trailing `/*`
/// globs, minus `exclude`) of the root manifest.
///
/// Cargo keeps an explicitly listed literal member even when the same path
/// appears in `exclude`; exclusions apply to glob-expanded members only,
/// compared as workspace-root-anchored path prefixes (#7904).
fn workspace_member_directories(root: &Path) -> Vec<PathBuf> {
    let Ok(text) = crate::bounded_input::read_metadata_toml(root.join("Cargo.toml")) else {
        return Vec::new();
    };
    let Ok(value) = text.parse::<toml::Table>() else {
        return Vec::new();
    };
    let Some(workspace) = value.get("workspace").and_then(toml::Value::as_table) else {
        return Vec::new();
    };
    let patterns = |key: &str| {
        workspace
            .get(key)
            .and_then(toml::Value::as_array)
            .map(|items| {
                items
                    .iter()
                    .filter_map(toml::Value::as_str)
                    .map(|item| item.trim_end_matches('/').to_string())
                    .collect::<Vec<_>>()
            })
            .unwrap_or_default()
    };
    let excluded = patterns("exclude");
    let mut members: Vec<(String, bool)> = Vec::new();
    for pattern in patterns("members") {
        if let Some(parent) = pattern.strip_suffix("/*") {
            use crate::analysis::committed_source::{absent_at_head, read_dir_at};
            let Ok(entries) = read_dir_at(&root.join(parent)) else {
                continue;
            };
            for entry in entries.flatten() {
                // A glob does not reach a member HEAD has no manifest for.
                if absent_at_head(&entry.path().join("Cargo.toml")) {
                    continue;
                }
                if let Some(name) = entry.file_name().to_str() {
                    members.push((format!("{parent}/{name}"), false));
                }
            }
        } else if !pattern.contains(['*', '?', '[']) {
            members.push((pattern, true));
        }
    }
    members
        .into_iter()
        .filter(|(member, from_literal_entry)| {
            if *from_literal_entry {
                return true;
            }
            let member_path = root.join(member);
            !excluded
                .iter()
                .any(|exclude| member_path.starts_with(root.join(exclude)))
        })
        .map(|(member, _)| PathBuf::from(member))
        .collect()
}

/// Source text of one Rust file as the index reads it.
///
/// rustc drops a leading UTF-8 byte-order mark before lexing, so the index
/// does too: left in place, the stray `U+FEFF` was a parse error, the whole
/// file fell to lexical fallback, and an item on line 1 lost its owner. The
/// mark has no newline, so line numbers are unchanged.
///
/// Bytes that are not UTF-8 do not abort the run: rustc rejects such a file,
/// so one stray fixture used to fail every `ripr check` in the workspace. The
/// text is decoded lossily and `not_utf8` is set so the caller keeps it on
/// lexical fallback and discloses `rust_source_not_utf8`.
///
/// rustc also reads each `\r\n` as `\n` (#14230). A Windows checkout with
/// `core.autocrlf` holds CRLF on disk while `git diff` hands ripr LF lines,
/// so the index reads the file as rustc and the diff do: otherwise a
/// multi-line oracle or value carried `\r` into every output, and the base
/// side rebuilt from the LF diff never matched the CRLF current item, which
/// silently dropped baseline-agreement withholding and read `exposed` where
/// Linux reads `weakly_exposed`. A lone `\r` is left as it is. Line numbers
/// are unchanged.
pub(crate) struct RustSourceText<'a> {
    pub(crate) text: std::borrow::Cow<'a, str>,
    pub(crate) not_utf8: bool,
}

pub(crate) fn rust_source_text(bytes: &[u8]) -> RustSourceText<'_> {
    let bytes = bytes.strip_prefix(UTF8_BOM).unwrap_or(bytes);
    let text = String::from_utf8_lossy(bytes);
    let not_utf8 = matches!(text, std::borrow::Cow::Owned(_));
    let text = crate::analysis::source_text::lf_cow(text);
    RustSourceText { text, not_utf8 }
}

/// Byte offset in a Rust file's on-disk `bytes` of `offset` in its
/// [`rust_source_text`] reading: the dropped byte-order mark and each `\r`
/// of a `\r\n` are added back. A writer splicing at a seam offset into the
/// file itself needs this, since the seam offset is in the reading (#14230).
pub(crate) fn rust_source_raw_offset(bytes: &[u8], offset: usize) -> usize {
    let skipped = if bytes.starts_with(UTF8_BOM) {
        UTF8_BOM.len()
    } else {
        0
    };
    crate::analysis::source_text::raw_offset(bytes, skipped, offset)
}

const UTF8_BOM: &[u8] = b"\xEF\xBB\xBF";

/// Typed static-limit reason for a Rust source that is not UTF-8.
pub(crate) const RUST_SOURCE_NOT_UTF8_REASON: &str = "static limit rust_source_not_utf8: the file is not valid UTF-8, which rustc rejects; indexed from a lossy decode on lexical fallback";

fn summarize_loaded_file(
    file: &Path,
    bytes: &[u8],
    adapter: &dyn RustSyntaxAdapter,
    fallback: &dyn RustSyntaxAdapter,
) -> Result<super::FileFacts, String> {
    let source = rust_source_text(bytes);
    if source.not_utf8 {
        let mut facts = fallback.summarize_file(file, &source.text)?;
        facts.used_lexical_fallback = true;
        return Ok(facts);
    }
    summarize_file_with_adapters(file, &source.text, adapter, fallback)
}

fn summarize_file_with_adapters(
    file: &Path,
    text: &str,
    adapter: &dyn RustSyntaxAdapter,
    fallback: &dyn RustSyntaxAdapter,
) -> Result<super::FileFacts, String> {
    match adapter.summarize_file(file, text) {
        Ok(facts) => Ok(facts),
        Err(_) => {
            let mut facts = fallback.summarize_file(file, text)?;
            // Belt-and-suspenders: the lexical adapter already sets this flag
            // internally (#2698), so this overwrite is redundant but harmless.
            facts.used_lexical_fallback = true;
            Ok(facts)
        }
    }
}

fn insert_file_summary(index: &mut RustIndex, file: PathBuf, summary: super::FileFacts) {
    index.insert_file(file, summary, true);
}

#[cfg(test)]
mod tests;

#[cfg(test)]
mod secondary_pass_tests;

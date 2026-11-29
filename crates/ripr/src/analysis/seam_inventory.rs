//! Repo seam inventory walker per RIPR-SPEC-0005.
//!
//! Walks production Rust files via the existing syntax adapter
//! (`rust_index::build_index`) and emits a deterministic
//! `Vec<RepoSeam>` from the `ProbeShapeFact` records each file already
//! produces. This is the v1 implementation; future PRs add test-grip
//! evidence (`analysis/test-grip-evidence-v1`) and seam classification
//! (`analysis/repo-ripr-classification-v1`).
//!
//! Determinism contract per the spec:
//!
//! 1. Two runs over the same source tree must produce the same seams in
//!    the same order regardless of file walk order.
//! 2. Test files do not generate production seams (they are filtered by
//!    the shared source-role model).
//!
//! Both contracts are pinned by tests in this file.

#[path = "seam_inventory/compact_prefill.rs"]
mod compact_prefill;

use super::classify::changed_error_variant;
use super::generated_rust_corpus::{
    AnalyzableRustCorpus, absent_changed_rust_file_limitations, discover_analyzable_rust_corpus,
    discover_analyzable_rust_corpus_for_changed_paths,
    discover_analyzable_rust_corpus_for_changed_paths_tolerating_unreadable,
    discover_analyzable_rust_corpus_tolerating_unreadable,
};
use super::owner_opt_out;
use super::rust_index::{self, ProbeShapeFact, ProbeShapeKind, RustIndex};
#[cfg(test)]
use super::seam_cache::CLASSIFIED_SEAM_CACHE_STORE_LIMIT;
#[cfg(test)]
use super::seam_cache::RepoSeamCountCache;
use super::seam_cache::{
    CLASSIFIED_SEAM_STORE_FAILURE_PATH, CORPUS_FINGERPRINT_STORE_FAILURE_PATH, CacheLoad,
    CachedSeamLimitInfo, CorpusFingerprintLookup, FileFactCacheStats, FileFactStoreError,
    FileFactStoreStage, FilesContentHashBuilder, RepoCorpusFingerprintCache, RepoSeamCacheKey,
    RepoSeamFactCache, WorkspaceKeyContext, claim_base_untrusted_reason_emission,
    classified_seam_cache_store_limit, compact_classified_seam_cache_store_limit,
    corpus_fingerprint,
};
#[cfg(test)]
use super::seam_classification::SeamGripClassCounts;
use super::seam_classification::{self, ClassifiedSeam};
use super::seams::{
    CrlfPairPositions, ExpectedSink, OwnerCallShape, RepoSeam, RequiredDiscriminator, SeamKind,
    build_line_starts, byte_span_to_lines_with_starts,
};
use super::test_grip_evidence;
use super::workspace;
use crate::analysis::cancellation;
use crate::analysis_outcome::AnalysisLimitation;
use crate::config::RiprConfig;
use std::collections::{BTreeMap, BTreeSet, HashSet};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::time::{Duration, Instant};

pub(crate) const REPO_EXPOSURE_SEAM_LIMIT_ENV: &str = "RIPR_REPO_EXPOSURE_SEAM_LIMIT";

/// Default cap on the number of seams analyzed in a single full-repo
/// `repo-exposure-json` run. This prevents pathological 41-minute runs
/// on giant workspaces. Operators can opt out via `RIPR_REPO_EXPOSURE_SEAM_LIMIT=0`.
pub(crate) const DEFAULT_REPO_EXPOSURE_SEAM_LIMIT: usize = 10_000;

/// Environment variable that overrides the pilot artifact seam budget.
/// Set to `0` to remove the cap (unbounded); any positive integer sets
/// the budget explicitly.  When unset, `DEFAULT_PILOT_SEAM_BUDGET` applies.
pub(crate) const PILOT_SEAM_BUDGET_ENV: &str = "RIPR_PILOT_SEAM_BUDGET";

/// Default cap on the number of seams written to pilot artifacts
/// (`repo-exposure.json` and `agent-seam-packets.json`).  2 000 seams
/// stay comfortably below 10 MB at typical per-seam evidence sizes.
/// Operators can raise or remove the cap via `RIPR_PILOT_SEAM_BUDGET`.
pub(crate) const DEFAULT_PILOT_SEAM_BUDGET: usize = 2_000;

/// Default inventory cap while a pilot run is active; `0` means no pilot run.
static PILOT_INVENTORY_DEFAULT: AtomicUsize = AtomicUsize::new(0);

/// Scopes the built-in inventory cap of one `ripr pilot` run to the pilot
/// artifact budget (#10726). Pilot ranks and writes at most
/// `DEFAULT_PILOT_SEAM_BUDGET` seams, so classifying the other
/// `DEFAULT_REPO_EXPOSURE_SEAM_LIMIT - DEFAULT_PILOT_SEAM_BUDGET` seams only
/// to discard them tripled the wall time on a mid-size repo (tokio: 38 s vs
/// 12 s) for an identical summary. Seams of the current change past the cap
/// are still classified by the change supplement, and an explicit
/// `RIPR_REPO_EXPOSURE_SEAM_LIMIT` (including `0`) still wins: only the
/// built-in default moves, and it keeps reporting `source: default`.
/// Dropping the guard restores the product default.
///
/// The cap is process-wide (a static, not thread-local, because inventory work
/// runs on worker threads): one pilot run at a time per process. The guard
/// serializes cap changes and restores the previous value on drop.
/// The only production holder is `ripr pilot`, whose entry point is private to
/// the CLI adapter module and is reached from the CLI dispatch alone: the LSP
/// and MCP adapters never call it and xtask runs the pilot binary as a
/// subprocess, so no other in-process analysis shares the lowered default.
#[must_use = "the pilot inventory default lasts only while the guard is held"]
pub(crate) struct PilotInventoryDefault {
    previous: usize,
    // Fields drop after `Drop::drop` runs, so the lock is released after the
    // cap is restored.
    _exclusive: std::sync::MutexGuard<'static, ()>,
}

impl PilotInventoryDefault {
    /// Validates `RIPR_PILOT_SEAM_BUDGET` (#4529) and scopes the default.
    /// The guard holds the mutator lock for its lifetime, so the scoped
    /// default cannot move under an in-flight analysis that reads it twice
    /// (the cache export input witness, #12421).
    pub(crate) fn enter() -> Result<Self, String> {
        let exclusive = PILOT_CAP_LOCK
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let cap = pilot_seam_budget()?.map_or(0, |(budget, _)| {
            budget.min(DEFAULT_REPO_EXPOSURE_SEAM_LIMIT)
        });
        let previous = PILOT_INVENTORY_DEFAULT.swap(cap, Ordering::Relaxed);
        Ok(Self {
            previous,
            _exclusive: exclusive,
        })
    }
}

/// Serializes changes to the process-wide pilot cap.
static PILOT_CAP_LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());

/// Test-only hold on the cap-mutator lock, for in-process tests whose behavior
/// spans two reads of the effective seam limit (the cache export input
/// witness, #12421, and every test that compares workspace cache keys, mappings
/// or inventories built by two separate reads: the key embeds the effective
/// limit, so a concurrent pilot moving it between the reads changes the key).
#[cfg(test)]
pub(crate) fn hold_seam_limit_mutators() -> std::sync::MutexGuard<'static, ()> {
    PILOT_CAP_LOCK
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
}

impl PilotInventoryDefault {
    /// Re-labels an inventory cut made by the pilot-scoped default cap as the
    /// pilot budget cut it stands in for: same analyzed and total counts, the
    /// budget's own source. `None` for any other cut (an explicit
    /// `RIPR_REPO_EXPOSURE_SEAM_LIMIT`, or a cap equal to the product default).
    pub(crate) fn as_budget_cut(info: Option<&SeamLimitInfo>) -> Option<SeamLimitInfo> {
        let cap = PILOT_INVENTORY_DEFAULT.load(Ordering::Relaxed);
        let info = info?;
        if cap == 0
            || cap >= DEFAULT_REPO_EXPOSURE_SEAM_LIMIT
            || info.source != SeamLimitSource::Default
        {
            return None;
        }
        let (_, source) = pilot_seam_budget().ok()??;
        Some(SeamLimitInfo {
            analyzed: info.analyzed,
            total: info.total,
            source,
        })
    }
}

impl Drop for PilotInventoryDefault {
    fn drop(&mut self) {
        PILOT_INVENTORY_DEFAULT.store(self.previous, Ordering::Relaxed);
    }
}

/// Walk production Rust files at `root` and emit the raw seam inventory.
/// Used by the `repo-seams-*` formats; the classified inventory used by
/// `repo-exposure-*` formats lives in [`inventory_classified_seams_at`].
pub(crate) fn inventory_seams_at_with_config(
    root: &Path,
    config: &RiprConfig,
) -> Result<Vec<RepoSeam>, String> {
    let rust_files = discover_analyzable_rust_corpus(root, config)?.analyzable;
    // Producer-owned source role (#3283).
    let mut context =
        workspace::context_for_files(root, rust_files.iter().map(|path| path.as_path()));
    context.production_like_targets = config.analysis().production_like_targets().clone();
    context.harness_targets = harness_targets_from_config(root, config);
    let production_files: Vec<PathBuf> = rust_files
        .iter()
        .filter(|p| workspace::seeds_repo_seams(p, &context))
        .cloned()
        .collect();

    // Index the full set so `find_owner_function` can resolve owners
    // even when the seam appears in a file the production filter
    // includes but tests reference.
    let index = rust_index::build_index_with_test_harnesses(
        root,
        &rust_files,
        harness_registrations(config),
    )?;
    inventory_seams_from_index_checked(&production_files, &index)
}

/// Whether a seam limit was the built-in default or explicitly configured
/// via the environment variable.
#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub(crate) enum SeamLimitSource {
    /// The limit came from `DEFAULT_REPO_EXPOSURE_SEAM_LIMIT` (env var unset).
    Default,
    /// The limit came from an explicit `RIPR_REPO_EXPOSURE_SEAM_LIMIT` setting.
    Configured,
}

impl SeamLimitSource {
    pub(crate) fn as_str(&self) -> &'static str {
        match self {
            Self::Default => "default",
            Self::Configured => "configured",
        }
    }
}

/// Carries information about a seam-limit truncation so the output
/// layer can self-declare when a run analyzed fewer seams than were
/// available.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct SeamLimitInfo {
    pub(crate) analyzed: usize,
    pub(crate) total: usize,
    pub(crate) source: SeamLimitSource,
}

impl SeamLimitInfo {
    /// The one truncation predicate: the limit left seams unanalyzed. The CLI
    /// repair gate and the MCP repair admission (#9108) both read it so the
    /// two cannot drift.
    pub(crate) fn is_truncated(&self) -> bool {
        self.analyzed < self.total
    }
}

impl From<CachedSeamLimitInfo> for SeamLimitInfo {
    fn from(cached: CachedSeamLimitInfo) -> Self {
        Self {
            analyzed: cached.analyzed,
            total: cached.total,
            source: cached.source,
        }
    }
}

impl From<&SeamLimitInfo> for CachedSeamLimitInfo {
    fn from(info: &SeamLimitInfo) -> Self {
        Self {
            analyzed: info.analyzed,
            total: info.total,
            source: info.source.clone(),
        }
    }
}

pub(crate) fn seam_facts_cache_miss_message(compact: bool) -> &'static str {
    if compact {
        "ripr: no usable compact cache entry for this workspace state; running the full compact classified walk"
    } else {
        "ripr: no usable cache entry for this workspace state; running the full classified walk"
    }
}

/// Set once by an invocation that already announced the full-repo audit path
/// (`ripr check --format repo-*`, #4945). Only those runs print the miss
/// notice: the same inventory also backs `agent stub`, `continue`, `pilot` and
/// the editor, whose stderr contracts (and `RIPR_QUIET`) must not change.
static ANNOUNCE_CACHE_MISS: AtomicBool = AtomicBool::new(false);

pub(crate) fn announce_seam_facts_cache_misses() {
    ANNOUNCE_CACHE_MISS.store(true, Ordering::Relaxed);
}

fn disclose_seam_facts_cache_miss(compact: bool) {
    if ANNOUNCE_CACHE_MISS.load(Ordering::Relaxed) {
        eprintln!("{}", seam_facts_cache_miss_message(compact));
    }
}

/// #13340: code before the fix could store a failed (fail-closed) walk under
/// the current schema and key. Such an entry is a transient fault, not the
/// answer for its inputs, so a loaded entry carrying the stand-in is a miss and
/// the walk recomputes (and overwrites it). Only the full classified family
/// needs this: the compact family derives evidence without an `EvidencePass`.
fn reject_stand_in_entry(
    load: CacheLoad<(
        Vec<ClassifiedSeam>,
        Option<CachedSeamLimitInfo>,
        Vec<PathBuf>,
    )>,
) -> CacheLoad<(
    Vec<ClassifiedSeam>,
    Option<CachedSeamLimitInfo>,
    Vec<PathBuf>,
)> {
    match load {
        CacheLoad::Hit((seams, ..))
            if seams
                .iter()
                .any(|seam| test_grip_evidence::is_incomplete_stand_in(&seam.evidence)) =>
        {
            CacheLoad::Miss
        }
        other => other,
    }
}

/// Walk production Rust files at `root` and emit per-seam evidence and
/// classification. This is the input to `output/repo-exposure-report-v1`.
/// The discard hook in `inventory_seams_at` from #237 is replaced by
/// this real consumer; evidence and classification are no longer
/// computed for the diff-free seam-only formats.
///
/// Consults the on-disk fact-layer cache
/// (`target/ripr/cache/repo-seam-facts/...`) before computing. Cache
/// hits skip the file walk, parse, evidence build, and classification
/// pipeline entirely. Misses and corrupt entries fall through to a
/// fresh compute and write the result for the next run. Cache
/// failures never fail the analysis.
#[cfg(test)]
pub(crate) fn inventory_classified_seams_at(root: &Path) -> Result<Vec<ClassifiedSeam>, String> {
    inventory_classified_seams_report_at_with_config(root, &RiprConfig::default())
        .map(|report| report.classified)
}

/// Classified inventory plus the generated-Rust files this run skipped so
/// repo-exposure can disclose them without a second corpus walk.
#[derive(Clone, Debug)]
pub(crate) struct ClassifiedSeamsReport {
    pub(crate) classified: Vec<ClassifiedSeam>,
    /// The key that admitted or produced this full Rust inventory. Keeping
    /// its consumed corpus identity avoids a later renderer hashing new
    /// workspace bytes for old classifications. Synthetic reports have none.
    pub(crate) corpus_key: Option<RepoSeamCacheKey>,
    /// Production-role files admitted by this run's discovery, independent of
    /// surviving seams. Recomputed before cache lookup, never inferred from gaps.
    pub(crate) analyzed_production_files: Vec<PathBuf>,
    /// This run's selected inputs differ from ordinary repo exposure, including
    /// evidence-only files. Recomputed at discovery, never reused from cache.
    pub(crate) diff_bound_corpus: bool,
    pub(crate) limit_info: Option<SeamLimitInfo>,
    pub(crate) skipped_generated: Vec<PathBuf>,
    pub(crate) naming_only_skips: Vec<PathBuf>,
    /// Rust files a parse limit declined (#9308). Their seams are
    /// under-credited, so a consumer must not read the run as complete.
    pub(crate) declined_rust_files: Vec<rust_index::DeclinedRustFile>,
    /// The evidence pass's own limitations (#13340): the one pass-wide
    /// `producer_failure` when its shared-table warm panicked and every seam
    /// carries the opaque stand-in. Empty for a healthy walk and for a cached
    /// replay, because a fail-closed walk is never stored.
    pub(crate) evidence_limitations: Vec<AnalysisLimitation>,
}

impl ClassifiedSeamsReport {
    /// Fail closed for a consumer that cannot render the pass-wide limitation
    /// (#13340). A walk whose evidence warm failed carries opaque stand-ins for
    /// every seam, so the error names `producer_failure`, states the failure is
    /// pass-wide, and names no causing file. Callers that can render the
    /// limitation read `evidence_limitations` instead.
    pub(crate) fn require_complete_evidence(&self, consumer: &str) -> Result<(), String> {
        refuse_failed_evidence(&self.evidence_limitations, consumer)
    }
}

/// The one refusal text for a consumer that cannot render the pass-wide
/// `producer_failure` limitation; the full and the scoped inventory share it.
fn refuse_failed_evidence(
    limitations: &[AnalysisLimitation],
    consumer: &str,
) -> Result<(), String> {
    match limitations.first() {
        None => Ok(()),
        Some(limitation) => Err(format!(
            "{consumer} refused: seam evidence failed ({}; {}): {}; next step: {}",
            limitation.kind.as_str(),
            // A named path is an unreadable-input gap this consumer cannot
            // render; only the unnamed walk failure is pass-wide.
            match limitation.path.as_deref() {
                Some(path) => format!("unreadable path `{path}`"),
                None => "pass-wide, no single file is the cause".to_owned(),
            },
            limitation
                .bounded_detail
                .as_deref()
                .unwrap_or("every seam reads as an opaque stand-in"),
            limitation.recovery.detail
        )),
    }
}

/// The lossy tuple form drops the report's limitations, so it refuses a failed
/// walk instead of returning the opaque stand-ins as a complete inventory.
pub(crate) fn inventory_classified_seams_at_with_config(
    root: &Path,
    config: &RiprConfig,
) -> Result<(Vec<ClassifiedSeam>, Option<SeamLimitInfo>), String> {
    let report = inventory_classified_seams_report_at_with_config(root, config)?;
    report.require_complete_evidence("seam inventory")?;
    Ok((report.classified, report.limit_info))
}

pub(crate) fn inventory_classified_seams_report_at_with_config(
    root: &Path,
    config: &RiprConfig,
) -> Result<ClassifiedSeamsReport, String> {
    inventory_classified_seams_report_inner(root, config, None, None)
}

/// Repair may lift a default cut when every file was admitted and the exact
/// inventory fits the ceiling. Ordinary and explicitly capped callers retain
/// the usual selection.
pub(crate) fn inventory_repair_seams_report(
    root: &Path,
    config: &RiprConfig,
    ceiling: usize,
) -> Result<ClassifiedSeamsReport, String> {
    inventory_classified_seams_report_inner(root, config, None, Some(ceiling))
}

/// Diff-aware pilot selection, using ordinary selected-path/byte cache identity.
pub(crate) fn inventory_pilot_seams_report_at_with_config(
    root: &Path,
    config: &RiprConfig,
    changed_paths: &[PathBuf],
) -> Result<ClassifiedSeamsReport, String> {
    inventory_classified_seams_report_inner(root, config, Some(changed_paths), None)
}

fn inventory_classified_seams_report_inner(
    root: &Path,
    config: &RiprConfig,
    changed_paths: Option<&[PathBuf]>,
    repair_ceiling: Option<usize>,
) -> Result<ClassifiedSeamsReport, String> {
    #[cfg(test)]
    WORKSPACE_CLASSIFIED_INVENTORIES.with(|count| count.set(count.get() + 1));
    // Store failures of the classified-seam and corpus-fingerprint families
    // are collected through the same bounded `{path, stage, error}` row
    // owner as file-fact failures (#9633) and surfaced once per run, success
    // or failure, on the opt-in trace channel.
    let mut family_store_failures = FileFactCacheStats::zero_work();
    let result = inventory_classified_seams_report_collect(
        root,
        config,
        changed_paths,
        repair_ceiling,
        &mut family_store_failures,
    );
    trace_cache_family_store_failures(&family_store_failures, result.as_ref().ok());
    result
}

fn inventory_classified_seams_report_collect(
    root: &Path,
    config: &RiprConfig,
    changed_paths: Option<&[PathBuf]>,
    repair_ceiling: Option<usize>,
    family_store_failures: &mut FileFactCacheStats,
) -> Result<ClassifiedSeamsReport, String> {
    let total_started = Instant::now();
    let cache = RepoSeamFactCache::at(root);
    let store_limit = classified_seam_cache_store_limit()?;
    // Refuse an invalid seam-limit override (#4529) before the cache lookup
    // and the index build, not after the work it was meant to bound.
    let limit_and_source = repo_exposure_seam_limit()?;
    let repair_ceiling = repair_ceiling.filter(|ceiling| {
        matches!(&limit_and_source, Some((limit, SeamLimitSource::Default)) if limit < ceiling)
    });
    // Ordinary complete hits (including small repos) are already valid for
    // repair. Only a widened result needs a separate identity: its full
    // inventory must never escape via a plain capped read.
    let repair_key = |key: &RepoSeamCacheKey, ceiling: usize| {
        let mut key = key.clone();
        key.seam_limit_key.push_str(&format!("_repair_{ceiling}"));
        key
    };
    let load = |key: &RepoSeamCacheKey| {
        let started = Instant::now();
        let ordinary = reject_stand_in_entry(cache.load_classified_seams_with_fallback(key));
        if let Some(ceiling) = repair_ceiling {
            match &ordinary {
                CacheLoad::Miss => {}
                CacheLoad::Hit((_, Some(cut), fallback))
                    if cut.total <= ceiling
                        && rust_index::declined_rust_files_at(root, fallback).is_empty() => {}
                CacheLoad::CorruptIgnored { reason }
                    if !super::seam_cache::is_base_untrusted_reason(reason) =>
                {
                    // Damage to one ordinary entry does not invalidate the
                    // independently published widened result.
                    trace_latency_phase("cache_load", "corrupt_ignored", started.elapsed());
                    eprintln!("ripr: repo seam cache entry ignored ({reason})");
                }
                _ => return (None, ordinary),
            }
            let widened = repair_key(key, ceiling);
            let loaded = reject_stand_in_entry(cache.load_classified_seams_with_fallback(&widened));
            return (Some(widened), loaded);
        }
        (None, ordinary)
    };
    let collect_started = Instant::now();
    let selection = match changed_paths {
        Some(paths) => discover_analyzable_rust_corpus_for_changed_paths_tolerating_unreadable(
            root, config, paths,
        ),
        None => discover_analyzable_rust_corpus_tolerating_unreadable(root, config)
            .map(|corpus| (corpus, false)),
    };
    let (corpus, diff_bound_corpus) = match selection {
        Ok(scan) => scan,
        Err(err) => {
            trace_latency_phase(
                "collect_workspace_state",
                "error",
                collect_started.elapsed(),
            );
            trace_latency_phase("total", "error", total_started.elapsed());
            return Err(err);
        }
    };
    // A skipped unreadable path is recomputed from this walk (never cached),
    // so a warm hit still discloses it; the cache key names only what was read.
    let unreadable_limitations =
        workspace::limitations_for_unreadable_unchanged_paths(&corpus.unreadable_paths)?;
    let rust_files = corpus.analyzable;
    let analyzed_production_files = production_files_with_role(root, config, &rust_files);
    let fingerprint = corpus.fingerprint;
    let skipped_generated = corpus.skipped_generated;
    let naming_only_skips = corpus.naming_only_skips;
    let inputs = workspace_key_inputs(root, config);

    // Stat-only fast path (issue #2108): when the corpus fingerprint store
    // holds a mapping for the current (path, mtime, size, ctime, device, inode on unix)
    // signature, the cache key is rebuilt without reading any file contents.
    let mut fingerprint_miss_key: Option<RepoSeamCacheKey> = None;
    if let Some(key) = fingerprint_cached_workspace_key(root, &inputs, fingerprint.as_deref()) {
        trace_latency_phase(
            "collect_workspace_state",
            "fingerprint",
            collect_started.elapsed(),
        );
        let cache_started = Instant::now();
        // Cooperative cancellation (#1972): a superseded or
        // deadline-expired refresh stops before the cache load path.
        cancellation::checkpoint()?;
        let (widened_key, loaded) = load(&key);
        match loaded {
            CacheLoad::Hit((cached, cached_limit_info, lexical_fallback_files)) => {
                trace_latency_phase("cache_load", "hit", cache_started.elapsed());
                trace_latency_phase("total", "cache_hit", total_started.elapsed());
                if let Some(disclosure) =
                    rust_index::lexical_fallback_disclosure_at(root, &lexical_fallback_files)
                {
                    eprintln!("{disclosure}");
                }
                // Preserve the run_status from the original run: a capped run
                // stored its SeamLimitInfo in the envelope; a complete run
                // stored None. Skipped generated paths come from this walk so
                // a warm hit still discloses files added after the cache write.
                return Ok(ClassifiedSeamsReport {
                    classified: cached,
                    corpus_key: Some(widened_key.unwrap_or(key)),
                    analyzed_production_files,
                    diff_bound_corpus,
                    limit_info: cached_limit_info.map(SeamLimitInfo::from),
                    skipped_generated,
                    naming_only_skips,
                    declined_rust_files: rust_index::declined_rust_files_at(
                        root,
                        &lexical_fallback_files,
                    ),
                    evidence_limitations: unreadable_limitations,
                });
            }
            CacheLoad::Miss => {
                trace_latency_phase("cache_load", "miss", cache_started.elapsed());
                // The stat-only key is byte-identical to the key the
                // single-pass build below derives, so a load under that
                // same ordinary lookup input cannot hit (including its
                // widened candidate); record it and disclose the miss
                // once at the authoritative load point (#12505).
                fingerprint_miss_key = Some(key);
            }
            CacheLoad::CorruptIgnored { reason } => {
                trace_latency_phase("cache_load", "corrupt_ignored", cache_started.elapsed());
                // #12432: a run-stable base-class reason reports once per
                // base per process; ordinary per-entry reasons always print.
                if claim_base_untrusted_reason_emission(&reason) {
                    eprintln!("ripr: repo seam cache entry ignored ({reason})");
                }
                fingerprint_miss_key = Some(key);
            }
        }
    }

    // Single-pass build (#8643, #6758) only on the fingerprint-miss
    // path: the fingerprint fast path above already attempted a cache
    // load under a byte-identical key and missed, so no cache load can
    // hit before the build and the streaming build may fold the
    // aggregate `files_content_hash` from the same bytes it parses. The
    // folded hash is byte-identical to the legacy two-pass key (pinned
    // by `streaming_collect_matches_legacy_hash_key_and_order`), and the
    // result is stored under the hash of exactly the bytes parsed, so
    // a corpus that moves mid-build can never be served as a later
    // run's stable state.
    //
    // With no fingerprint-derived key (always the case on Windows,
    // where `corpus_fingerprint` refuses to sign, #3848) a warm
    // classified-cache hit would otherwise pay a full index build
    // instead of only the hashing read, so keep the legacy order
    // there: hash collect -> cache load below -> build only on miss.
    let fingerprint_miss_gated = fingerprint_miss_key.is_some();
    let (state, prebuilt_index) = if fingerprint_miss_gated {
        let mut state = workspace_state_from_paths(root, config, rust_files);
        let build_started = Instant::now();
        let cached_index = match state.build_index_single_pass(config) {
            Ok(cached) => {
                trace_latency_phase("collect_workspace_state", "ok", collect_started.elapsed());
                (cached, build_started.elapsed())
            }
            Err(err) => {
                trace_latency_phase(
                    "collect_workspace_state",
                    "error",
                    collect_started.elapsed(),
                );
                trace_latency_phase("total", "error", total_started.elapsed());
                return Err(err);
            }
        };
        (state, Some(cached_index))
    } else {
        let state = match collect_workspace_state_from_files(root, config, rust_files) {
            Ok(state) => {
                trace_latency_phase("collect_workspace_state", "ok", collect_started.elapsed());
                state
            }
            Err(err) => {
                trace_latency_phase(
                    "collect_workspace_state",
                    "error",
                    collect_started.elapsed(),
                );
                trace_latency_phase("total", "error", total_started.elapsed());
                return Err(err);
            }
        };
        (state, None)
    };
    let key = state.cache_key();
    store_corpus_fingerprint_mapping(&state, fingerprint, &key, family_store_failures);
    // NOTE: the seam-limit key is baked into `key.filename()`, so a capped run
    // and an unbounded run never share a cache file — no fast-path bypass needed.
    let cache_started = Instant::now();
    trace_latency_phase(
        "cache_load",
        &format!("start_files_{}", state.files.len()),
        Duration::ZERO,
    );
    // Cooperative cancellation (#1972): a superseded or deadline-expired
    // refresh stops before the post-build cache load.
    cancellation::checkpoint()?;
    // The fingerprint fast path already missed under this exact key, so
    // reloading cannot hit; disclose that known miss once (#12505). Any
    // other key (no mapping, or the corpus moved during the build) still
    // gets its authoritative load.
    if fingerprint_miss_key.as_ref() == Some(&key) {
        trace_latency_phase("cache_load", "miss", cache_started.elapsed());
        disclose_seam_facts_cache_miss(false);
    } else {
        // The content-hash path (always used on Windows) must apply the
        // same ordinary-versus-widened selection and trust checks.
        let (widened_key, loaded) = load(&key);
        match loaded {
            CacheLoad::Hit((cached, cached_limit_info, lexical_fallback_files)) => {
                trace_latency_phase("cache_load", "hit", cache_started.elapsed());
                trace_latency_phase("total", "cache_hit", total_started.elapsed());
                if let Some(disclosure) =
                    rust_index::lexical_fallback_disclosure_at(root, &lexical_fallback_files)
                {
                    eprintln!("{disclosure}");
                }
                // Preserve the run_status from the original run: a capped run stored
                // its SeamLimitInfo in the envelope; a complete run stored None.
                return Ok(ClassifiedSeamsReport {
                    classified: cached,
                    corpus_key: Some(widened_key.unwrap_or(key)),
                    analyzed_production_files,
                    diff_bound_corpus,
                    limit_info: cached_limit_info.map(SeamLimitInfo::from),
                    skipped_generated,
                    naming_only_skips,
                    declined_rust_files: rust_index::declined_rust_files_at(
                        root,
                        &lexical_fallback_files,
                    ),
                    evidence_limitations: unreadable_limitations,
                });
            }
            CacheLoad::Miss => {
                trace_latency_phase("cache_load", "miss", cache_started.elapsed());
                disclose_seam_facts_cache_miss(false);
            }
            CacheLoad::CorruptIgnored { reason } => {
                trace_latency_phase("cache_load", "corrupt_ignored", cache_started.elapsed());
                // Advisory: surface the reason so operators can see why a
                // warm path degraded to cold. Never fail analysis.
                // #12432: a run-stable base-class reason reports once per base
                // per process; ordinary per-entry reasons always print.
                if claim_base_untrusted_reason_emission(&reason) {
                    eprintln!("ripr: repo seam cache entry ignored ({reason})");
                }
            }
        }
    }
    // Legacy (non-gated) path: the cache load above missed, so only
    // now pay the index build; `build_index` refuses a corpus that
    // moved after the hashing read, as before #8643.
    // The measured index build travels with the index so the
    // `file_fact_cache` phase reports it (`inventory.parse_index`).
    let (cached_index, index_build) = match prebuilt_index {
        Some(built) => built,
        None => match build_index_timed(&state, config) {
            Ok(built) => built,
            Err(err) => {
                trace_latency_phase("total", "error", total_started.elapsed());
                return Err(err);
            }
        },
    };
    let compute_started = Instant::now();
    trace_latency_phase("cold_compute", "start", Duration::ZERO);
    let (classified, limit_info, lexical_fallback_files, evidence_limitations) =
        match inventory_classified_seams_from_state_with_config(
            &state,
            cached_index,
            index_build,
            config,
            &analyzed_production_files,
            SeamInventoryBounds {
                limit_and_source: limit_and_source.clone(),
                repair_ceiling,
            },
            |classified, limit_info, lexical_fallback_files, index, pass, total| {
                let store_key = match (repair_ceiling, &limit_and_source) {
                    (Some(ceiling), Some((limit, _))) if classified.len() > *limit => {
                        repair_key(&key, ceiling)
                    }
                    _ => key.clone(),
                };
                trace_latency_phase("cold_compute", "ok", compute_started.elapsed());
                // #13340 applies before either full storage or compact prefill.
                // Keep this pass alive for canonical compact publication, but
                // never persist its transient fail-closed stand-ins.
                if pass.warm_failed() {
                    trace_latency_phase(
                        "cache_store",
                        "skipped_evidence_incomplete",
                        Duration::ZERO,
                    );
                    trace_latency_phase(
                        "compact_cache_prefill",
                        "skipped_evidence_incomplete",
                        Duration::ZERO,
                    );
                    return Ok(());
                }
                // Best-effort write: a write failure does not fail analysis. The
                // result is already in memory; the next run just sees a miss again.
                // Persist the limit_info so a warm-path load returns the correct run_status.
                let cached_limit_info: Option<CachedSeamLimitInfo> = limit_info.map(Into::into);
                let store_started = Instant::now();
                trace_latency_phase(
                    "cache_store",
                    &format!(
                        "start_classified_{}_limit_{}",
                        classified.len(),
                        store_limit
                    ),
                    Duration::ZERO,
                );
                let (store_status, stored) = match cache
                    .store_classified_seams_with_limit_and_fallback(
                        &store_key,
                        classified,
                        cached_limit_info.as_ref(),
                        lexical_fallback_files,
                        store_limit,
                    ) {
                    Ok(status) => {
                        if let Some(advisory) = &status.advisory {
                            eprintln!("ripr: {advisory}");
                        }
                        (status.label, true)
                    }
                    Err(reason) => {
                        eprintln!("ripr: repo seam cache store ignored ({reason})");
                        let label = cache_store_status_label(&reason);
                        family_store_failures.record_store_failure(
                            PathBuf::from(CLASSIFIED_SEAM_STORE_FAILURE_PATH),
                            FileFactStoreError {
                                stage: FileFactStoreStage::ClassifiedSeamStore,
                                message: reason,
                            },
                        );
                        (label, false)
                    }
                };
                trace_latency_phase("cache_store", &store_status, store_started.elapsed());

                if !stored {
                    return Ok(());
                }

                let prefill_started = Instant::now();
                let attempt = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                    compact_prefill::publish(
                        &state,
                        &store_key,
                        &analyzed_production_files,
                        index,
                        pass,
                        total,
                        lexical_fallback_files,
                    )
                }));
                let status = match attempt {
                    Ok(Ok(status)) => status.label,
                    Ok(Err(failure)) => {
                        cancellation::checkpoint()?;
                        if failure.inputs_changed {
                            return Err(failure.message);
                        }
                        let label = cache_store_status_label(&failure.message);
                        family_store_failures.record_store_failure(
                            PathBuf::from("repo-compact-classified-seams"),
                            FileFactStoreError {
                                stage: FileFactStoreStage::ClassifiedSeamStore,
                                message: failure.message,
                            },
                        );
                        label
                    }
                    Err(_) => "skipped_compact_prefill_panic".to_string(),
                };
                trace_latency_phase("compact_cache_prefill", &status, prefill_started.elapsed());
                cancellation::checkpoint()?;
                Ok(())
            },
        ) {
            Ok(pair) => pair,
            Err(err) => {
                trace_latency_phase("cold_compute", "error", compute_started.elapsed());
                trace_latency_phase("total", "error", total_started.elapsed());
                return Err(err);
            }
        };
    let key = match (repair_ceiling, limit_and_source) {
        (Some(ceiling), Some((limit, _))) if classified.len() > limit => repair_key(&key, ceiling),
        _ => key,
    };
    trace_latency_phase("total", "computed", total_started.elapsed());
    Ok(ClassifiedSeamsReport {
        classified,
        // The key names the corpus inputs (provenance stamping), not this
        // result, and no consumer replays a result by it, so a failed-closed
        // walk keeps it even though its result was not stored (#13340).
        corpus_key: key.is_reusable().then_some(key),
        analyzed_production_files,
        diff_bound_corpus,
        limit_info,
        skipped_generated,
        naming_only_skips,
        declined_rust_files: rust_index::declined_rust_files_at(root, &lexical_fallback_files),
        evidence_limitations: evidence_limitations
            .into_iter()
            .chain(unreadable_limitations)
            .collect(),
    })
}

/// Return the workspace cache identity used by the full classified inventory.
///
/// Targeted rerun parity uses this explicit identity check so a narrow result
/// cannot be accepted against a different manifest, policy, or toolchain
/// state than the full pipeline invocation.
pub(crate) fn workspace_cache_key_at_with_config(
    root: &Path,
    config: &RiprConfig,
) -> Result<super::seam_cache::RepoSeamCacheKey, String> {
    workspace_cache_key_for_corpus(root, config, scan_corpus_fingerprint(root, config)?)
}

/// Current corpus identity and production membership from the same discovery
/// and role authority as the full inventory, without running the classifier.
pub(crate) fn workspace_cache_key_and_production_files_at_with_config(
    root: &Path,
    config: &RiprConfig,
) -> Result<(RepoSeamCacheKey, Vec<PathBuf>), String> {
    let corpus = scan_corpus_fingerprint(root, config)?;
    let production_files = production_files_with_role(root, config, &corpus.analyzable);
    let key = workspace_cache_key_for_corpus(root, config, corpus)?;
    Ok((key, production_files))
}

fn workspace_cache_key_for_corpus(
    root: &Path,
    config: &RiprConfig,
    corpus: AnalyzableRustCorpus,
) -> Result<RepoSeamCacheKey, String> {
    let inputs = workspace_key_inputs(root, config);
    // Fingerprint fast path (issue #2108): a stored mapping yields the
    // byte-identical key without reading any file contents.
    if let Some(key) =
        fingerprint_cached_workspace_key(root, &inputs, corpus.fingerprint.as_deref())
    {
        key.require_reusable()?;
        return Ok(key);
    }
    let state = collect_workspace_state_from_files(root, config, corpus.analyzable)?;
    let key = state.cache_key();
    key.require_reusable()?;
    // This key-only entry point has no receipt channel; the failure still
    // reaches the ordinary stderr sentence inside the store helper.
    store_corpus_fingerprint_mapping(
        &state,
        corpus.fingerprint,
        &key,
        &mut FileFactCacheStats::zero_work(),
    );
    Ok(key)
}

/// The one owner of the wall-clock phase line and of the end-of-run
/// resource-cost receipt (#5213).
use super::resource_cost::{self as latency_trace, trace_latency_phase};

/// A bounded, typed diagnostic channel for the latency runner. The ordinary
/// human phase label cannot represent failure identities or overflow.
fn trace_file_fact_cache(stats: &FileFactCacheStats) {
    for line in file_fact_store_failure_summary(stats) {
        eprintln!("{}", crate::terminal_text::terminal_safe(line));
    }
    if !latency_trace::latency_trace_enabled() {
        return;
    }
    eprintln!(
        "{}{}",
        latency_trace::authenticated_receipt_prefix(FILE_FACT_CACHE_RECEIPT_PREFIX),
        file_fact_cache_receipt(stats)
    );
}

/// Prefix of the opt-in file-fact cache receipt line on stderr.
const FILE_FACT_CACHE_RECEIPT_PREFIX: &str = "ripr_file_fact_cache_receipt ";

/// Prefix of the opt-in classified-seam / corpus-fingerprint store receipt.
const CACHE_FAMILY_STORE_RECEIPT_PREFIX: &str = "ripr_cache_family_store_receipt ";

/// Emit the classified-seam and corpus-fingerprint store outcome once per run
/// on the opt-in trace channel: the same bounded `{path, stage, error}` rows
/// and dropped count as the file-fact receipt, always present (an empty row
/// list is the healthy state, so a consumer can tell it from a missing line).
fn trace_cache_family_store_failures(
    stats: &FileFactCacheStats,
    report: Option<&ClassifiedSeamsReport>,
) {
    if !latency_trace::latency_trace_enabled() {
        return;
    }
    let mut receipt = cache_family_store_receipt(stats);
    receipt["subject"] = report.map_or(serde_json::Value::Null, run_subject);
    eprintln!(
        "{}{}",
        latency_trace::authenticated_receipt_prefix(CACHE_FAMILY_STORE_RECEIPT_PREFIX),
        receipt
    );
}

/// What this run analyzed, as the producer saw it: the cache key identity
/// (sources, config, manifests, toolchain, seam limit) and digests of the
/// generated, naming-only and declined file disclosures. A harness comparing
/// two runs uses it to refuse to compare runs over different subjects.
/// `cache_key` is `null` when the run had no reusable key.
fn run_subject(report: &ClassifiedSeamsReport) -> serde_json::Value {
    let digest = |text: String| super::seam_cache::stable_input_hash(text.as_bytes());
    serde_json::json!({
        "cache_key": report.corpus_key.as_ref().map(|key| digest(key.filename())),
        "skipped_generated": digest(format!("{:?}", report.skipped_generated)),
        "naming_only_skips": digest(format!("{:?}", report.naming_only_skips)),
        "declined_rust_files": digest(format!("{:?}", report.declined_rust_files)),
        "diff_bound_corpus": report.diff_bound_corpus,
    })
}

fn cache_family_store_receipt(stats: &FileFactCacheStats) -> serde_json::Value {
    serde_json::json!({
        "schema_version": "0.1",
        "store_errors": stats.store_errors,
        "store_failures": file_fact_store_failure_rows(stats),
        "store_failures_dropped": stats.store_failures_dropped,
    })
}

/// Bounded `{path, stage, error}` store-failure rows, shared by the opt-in
/// trace receipt, the ordinary stderr summary and the targeted-rerun JSON
/// (#9503) so every surface names the same failures.
pub(crate) fn file_fact_store_failure_rows(stats: &FileFactCacheStats) -> Vec<serde_json::Value> {
    stats
        .store_failures
        .iter()
        .map(|failure| {
            serde_json::json!({
                "path": portable_store_failure_path(&failure.path),
                "stage": failure.stage,
                "error": portable_store_failure_error(&failure.error),
            })
        })
        .collect()
}

/// Ordinary (non-trace) stderr disclosure of file-fact store failures (#9503):
/// the count alone was anonymous. Prints at most [`ORDINARY_STORE_FAILURE_LINES`]
/// rows and states the remainder, so a broken cache cannot flood the terminal.
const ORDINARY_STORE_FAILURE_LINES: usize = 5;

pub(crate) fn file_fact_store_failure_summary(stats: &FileFactCacheStats) -> Vec<String> {
    if stats.store_errors == 0 {
        return Vec::new();
    }
    let rows = file_fact_store_failure_rows(stats);
    let mut lines = vec![format!(
        "ripr: {} repo file fact cache store failure(s); results are recomputed, not stale",
        stats.store_errors
    )];
    for row in rows.iter().take(ORDINARY_STORE_FAILURE_LINES) {
        let path = row["path"].as_str().unwrap_or("(unrepresentable path)");
        lines.push(format!(
            "ripr:   {path} [{}]: {}",
            row["stage"].as_str().unwrap_or("unknown"),
            row["error"].as_str().unwrap_or("unknown")
        ));
    }
    let unlisted = stats
        .store_errors
        .saturating_sub(rows.len().min(ORDINARY_STORE_FAILURE_LINES));
    if unlisted > 0 {
        lines.push(format!("ripr:   ... and {unlisted} more store failure(s)"));
    }
    lines
}

pub(crate) fn file_fact_cache_receipt(stats: &FileFactCacheStats) -> serde_json::Value {
    let rows = file_fact_store_failure_rows(stats);
    serde_json::json!({
        "schema_version": "0.1",
        "hits": stats.hits,
        "misses": stats.misses,
        "invalidated": stats.invalidated_files.len(),
        "corrupt_ignored": stats.corrupt_ignored,
        "stores": stats.stores,
        "store_errors": stats.store_errors,
        "store_failures": rows,
        "store_failures_dropped": stats.store_failures_dropped,
    })
}

/// Join path components with `/`. Components come from the native parser, so
/// a Windows `\\` separator splits while a literal `\\` in a Unix file name
/// does not. A name that is not UTF-8 or that holds a `\\` has no portable
/// spelling: it is `null` rather than a lossy rewrite that names another file.
fn portable_store_failure_path(path: &Path) -> Option<String> {
    let mut parts = Vec::new();
    for component in path.components() {
        if !matches!(component, std::path::Component::Normal(_)) {
            return None;
        }
        let part = component.as_os_str().to_str()?;
        if part.contains('\\') || (parts.is_empty() && part.as_bytes().get(1) == Some(&b':')) {
            return None;
        }
        parts.push(part);
    }
    (!parts.is_empty()).then(|| parts.join("/"))
}

/// Store errors are normally path-free, but an unexpected producer message
/// must not disclose a host path through the public receipt or stderr.
fn portable_store_failure_error(error: &str) -> &str {
    if !error.contains(['/', '\\']) {
        return error;
    }
    // A native OS error may itself contain a slash (for example Linux EIO or
    // Windows error 1117). Only accept the exact platform-generated message,
    // optionally following a path-free producer context and a single `: `.
    let native = error
        .rsplit_once(" (os error ")
        .and_then(|(_, code)| code.strip_suffix(')'))
        .and_then(|code| code.parse::<i32>().ok())
        .map(|code| std::io::Error::from_raw_os_error(code).to_string());
    let safe_context = native
        .as_deref()
        .and_then(|detail| error.strip_suffix(detail))
        .is_some_and(|prefix| {
            prefix.is_empty()
                || prefix
                    .strip_suffix(": ")
                    .is_some_and(|context| !context.contains(['/', '\\', ':']))
        });
    if safe_context {
        error
    } else {
        "details withheld: error contains a path separator"
    }
}

fn cache_store_status_label(reason: &str) -> String {
    let mut label = String::from("ignored_");
    for ch in reason.chars() {
        if ch.is_ascii_alphanumeric() || ch == '_' || ch == '-' {
            label.push(ch);
        } else {
            label.push('_');
        }
        if label.len() >= 160 {
            break;
        }
    }
    label
}

/// Fail closed for a caller whose result has no limitation channel (#13340).
/// A seam-evidence pass whose shared-table warm panicked answered every seam
/// with the opaque stand-in; a caller that cannot carry the pass-wide
/// `producer_failure` limitation must not return those seams as a complete
/// result. The error names the limitation's bounded detail, never a cause file.
fn require_complete_evidence(
    limitations: &[crate::analysis_outcome::AnalysisLimitation],
    caller: &str,
) -> Result<(), String> {
    match limitations.first() {
        None => Ok(()),
        Some(limitation) => Err(format!(
            "{caller} stopped: seam evidence was incomplete ({})",
            limitation
                .bounded_detail
                .as_deref()
                .unwrap_or("pass-wide producer failure")
        )),
    }
}

/// Cold-path inventory + classify with no cache. Used by the cached
/// entry point on miss and by tests that want to drive the pipeline
/// directly. Stays crate-private; the public entry is the cached
/// function above.
#[cfg(test)]
pub(crate) fn inventory_classified_seams_uncached_with_config(
    root: &Path,
    config: &RiprConfig,
) -> Result<Vec<ClassifiedSeam>, String> {
    let discover_started = Instant::now();
    let rust_files = match discover_analyzable_rust_corpus(root, config) {
        Ok(corpus) => {
            trace_latency_phase("discover_rust_files", "ok", discover_started.elapsed());
            corpus.analyzable
        }
        Err(err) => {
            trace_latency_phase("discover_rust_files", "error", discover_started.elapsed());
            return Err(err);
        }
    };
    let filter_started = Instant::now();
    // Same shared role authority as the production paths (#3285).
    let mut uncached_context =
        workspace::context_for_files(root, rust_files.iter().map(|path| path.as_path()));
    uncached_context.production_like_targets = config.analysis().production_like_targets().clone();
    uncached_context.harness_targets = harness_targets_from_config(root, config);
    let production_files: Vec<PathBuf> = rust_files
        .iter()
        .filter(|p| workspace::seeds_repo_seams(p, &uncached_context))
        .cloned()
        .collect();
    trace_latency_phase("filter_production_files", "ok", filter_started.elapsed());

    let index_started = Instant::now();
    let mut index = match rust_index::build_index_with_test_harnesses(
        root,
        &rust_files,
        harness_registrations(config),
    ) {
        Ok(index) => {
            trace_latency_phase("build_index", "ok", index_started.elapsed());
            index
        }
        Err(err) => {
            trace_latency_phase("build_index", "error", index_started.elapsed());
            return Err(err);
        }
    };
    let policy_started = Instant::now();
    rust_index::apply_oracle_policy(&mut index, config.oracles());
    trace_latency_phase("apply_oracle_policy", "ok", policy_started.elapsed());
    let seams_started = Instant::now();
    let (seams, shared_context) =
        inventory_seams_from_index_checked_with_context(&production_files, &index)?;
    trace_latency_phase("inventory_seams", "ok", seams_started.elapsed());
    let evidence_started = Instant::now();
    let (evidence, evidence_limitations) =
        test_grip_evidence::evidence_for_seams_reporting_failure_with_shared_context(
            &seams,
            &index,
            shared_context,
        )?;
    require_complete_evidence(&evidence_limitations, "uncached seam walk")?;
    trace_latency_phase("evidence_for_seams", "ok", evidence_started.elapsed());
    let classify_started = Instant::now();
    let classified =
        classify_seams_owned_retaining(seams, evidence, super::witness::repo_adapter_input(false));
    trace_latency_phase("classify_seams", "ok", classify_started.elapsed());
    Ok(classified)
}

/// Walk production Rust files at `root` and return compact seam grip
/// class counts. Repo badges use this path because they need headline
/// counts but not full per-seam evidence or related-test payloads.
#[cfg(test)]
pub(crate) fn inventory_seam_grip_class_counts_at_with_config(
    root: &Path,
    config: &RiprConfig,
) -> Result<SeamGripClassCounts, String> {
    let cache = RepoSeamCountCache::at(root);
    // No fingerprint-derived key exists for the count cache, so a
    // build-first single pass would make every warm count hit pay a
    // full index build instead of only the hashing read (#8643).
    // Keep the legacy order: hash collect -> load -> build on miss.
    let state = collect_workspace_state(root, config)?;
    let key = state.cache_key();
    match cache.load_counts(&key) {
        CacheLoad::Hit(cached) => return Ok(cached),
        CacheLoad::Miss => {}
        CacheLoad::CorruptIgnored { reason } => {
            if claim_base_untrusted_reason_emission(&reason) {
                eprintln!("ripr: repo seam count cache entry ignored ({reason})");
            }
        }
    }
    let cached_index = state.build_index(config)?;
    let counts =
        inventory_seam_grip_class_counts_from_state_with_config(&state, cached_index, config)?;
    let _ = cache.store_counts(&key, &counts);
    Ok(counts)
}

/// Walk production Rust files at `root` and return compact classified seams.
///
/// Public badge projection needs canonical gap grouping and actionability, but
/// not the full related-test/evidence payload carried by repo exposure. This
/// mirrors the compact repo-badge count path while retaining the seam records
/// needed to deduplicate canonical repair items.
pub(crate) fn inventory_compact_classified_seams_at_with_config(
    root: &Path,
    config: &RiprConfig,
) -> Result<Vec<ClassifiedSeam>, String> {
    let total_started = Instant::now();
    let store_limit = compact_classified_seam_cache_store_limit()?;
    let cache = RepoSeamFactCache::at_compact_classified(root);
    let corpus = scan_corpus_fingerprint(root, config)?;
    let rust_files = corpus.analyzable;
    let fingerprint = corpus.fingerprint;
    let inputs = workspace_key_inputs(root, config);

    // Stat-only fast path (issue #2108): rebuild the byte-identical cache
    // key from the corpus fingerprint store when the signature is unchanged.
    let mut fingerprint_miss_key: Option<RepoSeamCacheKey> = None;
    if let Some(key) = fingerprint_cached_workspace_key(root, &inputs, fingerprint.as_deref()) {
        let cache_started = Instant::now();
        match reject_stand_in_entry(cache.load_classified_seams_with_fallback(&key)) {
            CacheLoad::Hit((cached, _limit_info, lexical_fallback_files)) => {
                trace_latency_phase("compact_cache_load", "hit", cache_started.elapsed());
                trace_latency_phase("total", "compact_cache_hit", total_started.elapsed());
                if let Some(disclosure) =
                    rust_index::lexical_fallback_disclosure_at(root, &lexical_fallback_files)
                {
                    eprintln!("{disclosure}");
                }
                return Ok(cached);
            }
            CacheLoad::Miss => {
                trace_latency_phase("compact_cache_load", "miss", cache_started.elapsed());
                // Disclosed once at the authoritative load below (#12505).
                fingerprint_miss_key = Some(key);
            }
            CacheLoad::CorruptIgnored { reason } => {
                trace_latency_phase(
                    "compact_cache_load",
                    "corrupt_ignored",
                    cache_started.elapsed(),
                );
                if claim_base_untrusted_reason_emission(&reason) {
                    eprintln!("ripr: compact repo seam cache entry ignored ({reason})");
                }
                fingerprint_miss_key = Some(key);
            }
        }
    }

    // Single-pass build (#8643) only when the fingerprint path above
    // already proved this exact key misses, as in the full classified
    // path. With no fingerprint-derived key (always on Windows), keep
    // the legacy order: hash collect -> cache load -> build on miss,
    // so a warm compact hit pays only the hashing read.
    let (state, prebuilt_index) = if fingerprint_miss_key.is_some() {
        let mut state = workspace_state_from_paths(root, config, rust_files);
        let build_started = Instant::now();
        let cached_index = state.build_index_single_pass(config)?;
        (state, Some((cached_index, build_started.elapsed())))
    } else {
        let state = collect_workspace_state_from_files(root, config, rust_files)?;
        (state, None)
    };
    let key = state.cache_key();
    // The compact (badge) path has no receipt channel yet; its store failures
    // keep the ordinary stderr sentence.
    store_corpus_fingerprint_mapping(
        &state,
        fingerprint,
        &key,
        &mut FileFactCacheStats::zero_work(),
    );
    let cache_started = Instant::now();
    if fingerprint_miss_key.as_ref() == Some(&key) {
        // The fingerprint load already missed under this exact key.
        trace_latency_phase("compact_cache_load", "miss", cache_started.elapsed());
        disclose_seam_facts_cache_miss(true);
    } else {
        match reject_stand_in_entry(cache.load_classified_seams_with_fallback(&key)) {
            CacheLoad::Hit((cached, _limit_info, lexical_fallback_files)) => {
                trace_latency_phase("compact_cache_load", "hit", cache_started.elapsed());
                trace_latency_phase("total", "compact_cache_hit", total_started.elapsed());
                if let Some(disclosure) =
                    rust_index::lexical_fallback_disclosure_at(root, &lexical_fallback_files)
                {
                    eprintln!("{disclosure}");
                }
                return Ok(cached);
            }
            CacheLoad::Miss => {
                trace_latency_phase("compact_cache_load", "miss", cache_started.elapsed());
                disclose_seam_facts_cache_miss(true);
            }
            CacheLoad::CorruptIgnored { reason } => {
                trace_latency_phase(
                    "compact_cache_load",
                    "corrupt_ignored",
                    cache_started.elapsed(),
                );
                if claim_base_untrusted_reason_emission(&reason) {
                    eprintln!("ripr: compact repo seam cache entry ignored ({reason})");
                }
            }
        }
    }

    let (cached_index, index_build) = match prebuilt_index {
        Some(built) => built,
        None => build_index_timed(&state, config)?,
    };
    let (classified, lexical_fallback_files) =
        inventory_compact_classified_seams_from_state_with_config(
            &state,
            cached_index,
            index_build,
            config,
        )?;
    let store_started = Instant::now();
    trace_latency_phase(
        "compact_cache_store",
        &format!(
            "start_classified_{}_limit_{}",
            classified.len(),
            store_limit
        ),
        Duration::ZERO,
    );
    let store_status = match cache.store_compact_classified_seams_with_limit_and_fallback(
        &key,
        &classified,
        &lexical_fallback_files,
        store_limit,
    ) {
        Ok(status) => {
            if let Some(advisory) = &status.advisory {
                eprintln!("ripr: {advisory}");
            }
            status.label
        }
        Err(reason) => {
            eprintln!("ripr: compact repo seam cache store ignored ({reason})");
            cache_store_status_label(&reason)
        }
    };
    trace_latency_phase(
        "compact_cache_store",
        &store_status,
        store_started.elapsed(),
    );
    trace_latency_phase("total", "compact_computed", total_started.elapsed());
    Ok(classified)
}

#[cfg(test)]
fn inventory_seam_grip_class_counts_uncached_with_config(
    root: &Path,
    config: &RiprConfig,
) -> Result<SeamGripClassCounts, String> {
    let rust_files = discover_analyzable_rust_corpus(root, config)?.analyzable;
    // Producer-owned source role (#3283).
    let mut context =
        workspace::context_for_files(root, rust_files.iter().map(|path| path.as_path()));
    context.production_like_targets = config.analysis().production_like_targets().clone();
    context.harness_targets = harness_targets_from_config(root, config);
    let production_files: Vec<PathBuf> = rust_files
        .iter()
        .filter(|p| workspace::seeds_repo_seams(p, &context))
        .cloned()
        .collect();

    let mut index = rust_index::build_index_with_test_harnesses(
        root,
        &rust_files,
        harness_registrations(config),
    )?;
    rust_index::apply_oracle_policy(&mut index, config.oracles());
    let seams = inventory_seams_from_index_checked(&production_files, &index)?;
    let mut counts = SeamGripClassCounts::new(seams.len());
    let context = test_grip_evidence::CompactGripContext::new(&index);
    for seam in &seams {
        let evidence = test_grip_evidence::compact_evidence_for_seam(seam, &context);
        cancellation::checkpoint()?;
        let class = seam_classification::classify_seam(seam, &evidence);
        counts.increment(class);
    }
    Ok(counts)
}

/// Build the index on the legacy two-pass order and measure the build, so
/// the `file_fact_cache` phase reports the real duration.
fn build_index_timed(
    state: &OwnedWorkspaceState,
    config: &RiprConfig,
) -> Result<(super::facts::CachedRustIndex, Duration), String> {
    let build_started = Instant::now();
    let cached = state.build_index(config)?;
    Ok((cached, build_started.elapsed()))
}

fn inventory_compact_classified_seams_from_state_with_config(
    state: &OwnedWorkspaceState,
    mut cached: super::facts::CachedRustIndex,
    index_build: Duration,
    config: &RiprConfig,
) -> Result<(Vec<ClassifiedSeam>, Vec<PathBuf>), String> {
    let production_files = production_files_from_state_with_role(state, config);
    trace_latency_phase(
        "file_fact_cache",
        &format!(
            "start_files_{}_production_{}",
            state.files.len(),
            production_files.len()
        ),
        Duration::ZERO,
    );
    cancellation::checkpoint()?;
    trace_latency_phase(
        "file_fact_cache",
        &cached.file_fact_cache.status_label(),
        index_build,
    );
    rust_index::apply_oracle_policy(&mut cached.index, config.oracles());
    let lexical_fallback_files = rust_index::lexical_fallback_files(&cached.index);
    let seams = inventory_seams_from_index_checked(&production_files, &cached.index)?;
    let classified = compact_classified_seams_from_seams(&seams, &cached.index)?;
    Ok((classified, lexical_fallback_files))
}

/// Classify `seams` with the compact evidence projection against `index`.
///
/// The exact per-seam projection the compact cold walk uses, shared with the
/// classified cold walk's dual publication (#12506) so both paths store
/// records the compact family serves identically.
fn compact_classified_seams_from_seams<'a>(
    seams: impl IntoIterator<Item = &'a RepoSeam>,
    index: &RustIndex,
) -> Result<Vec<ClassifiedSeam>, String> {
    use rayon::prelude::*;

    let seams: Vec<&RepoSeam> = seams.into_iter().collect();
    let context = test_grip_evidence::CompactGripContext::new(index);
    // Seams are independent and the context's memos are keyed, so the walk
    // runs on the rayon pool the classified evidence pass already uses. An
    // indexed parallel collect keeps input order, so the records are the
    // serial loop's records. Workers do not inherit this thread's
    // cancellation token or committed-source overlay; each seam re-enters
    // both, and one interrupted seam fails the whole walk as before.
    let token = cancellation::current_token();
    let overlay = super::committed_source::current_overlay();
    seams
        .par_iter()
        .map_init(super::syntax::run_memo::enter, |_scope, &seam| {
            cancellation::with_optional_token(token.as_ref(), || {
                super::committed_source::with_overlay(overlay.clone(), || {
                    cancellation::checkpoint()?;
                    let evidence = test_grip_evidence::compact_evidence_for_seam(seam, &context);
                    cancellation::checkpoint()?;
                    let class = seam_classification::classify_seam(seam, &evidence);
                    Ok(ClassifiedSeam {
                        evidence,
                        seam: seam.clone(),
                        class,
                    })
                })
            })
        })
        .collect()
}

/// Classified seams, the seam-limit fact, lexical-fallback files, compact
/// records derived for the same seams (#12506), and the evidence pass's
/// limitations (#13340): a non-empty list means it failed closed, so the
/// result is not stored and its derived compact records are not published.
type ClassifiedSeamInventory = (
    Vec<ClassifiedSeam>,
    Option<SeamLimitInfo>,
    Vec<PathBuf>,
    Vec<AnalysisLimitation>,
);

struct SeamInventoryBounds {
    limit_and_source: Option<(usize, SeamLimitSource)>,
    repair_ceiling: Option<usize>,
}

fn inventory_classified_seams_from_state_with_config(
    state: &OwnedWorkspaceState,
    mut cached: super::facts::CachedRustIndex,
    index_build: Duration,
    config: &RiprConfig,
    production_files: &[PathBuf],
    bounds: SeamInventoryBounds,
    publish: impl for<'index> FnOnce(
        &[ClassifiedSeam],
        Option<&SeamLimitInfo>,
        &[PathBuf],
        &'index RustIndex,
        &test_grip_evidence::EvidencePass<'index>,
        usize,
    ) -> Result<(), String>,
) -> Result<ClassifiedSeamInventory, String> {
    let SeamInventoryBounds {
        limit_and_source,
        repair_ceiling,
    } = bounds;
    trace_latency_phase(
        "file_fact_cache",
        &format!(
            "start_files_{}_production_{}",
            state.files.len(),
            production_files.len()
        ),
        Duration::ZERO,
    );
    trace_latency_phase(
        "file_fact_cache",
        &cached.file_fact_cache.status_label(),
        index_build,
    );
    trace_file_fact_cache(&cached.file_fact_cache);
    let policy_started = Instant::now();
    rust_index::apply_oracle_policy(&mut cached.index, config.oracles());
    let lexical_fallback_files = rust_index::lexical_fallback_files(&cached.index);
    trace_latency_phase("apply_oracle_policy", "ok", policy_started.elapsed());
    let seams_started = Instant::now();
    // Resolve the cap before construction (issue #4997) so inventory
    // retains at most K seam objects instead of materializing the full
    // vector and truncating after. An invalid limit errors here, before
    // inventory work, rather than after; every other behavior is unchanged.
    let repair_ceiling =
        repair_ceiling.filter(|_| rust_index::declined_rust_files(&cached.index).is_empty());
    let limit = limit_and_source.as_ref().map(|(limit, _)| *limit);
    let (bounded, shared_context) = inventory_seams_from_index_bounded_with_context(
        production_files,
        &cached.index,
        repair_ceiling.or(limit),
    )?;
    cancellation::checkpoint()?;
    // The retained-object peak is production-observable here (issue #4997):
    // the retained prefix stays within K while the trace reports the peak
    // retained count. It excludes the single in-flight candidate that
    // `push` owns while it decides membership.
    trace_latency_phase(
        "inventory_seams",
        &format!("ok peak_retained_seams={}", bounded.peak_retained),
        seams_started.elapsed(),
    );
    let mut seams = bounded.seams;
    let limit_info = limit_and_source.and_then(|(limit, source)| {
        if bounded.total_unique <= repair_ceiling.unwrap_or(limit) {
            None
        } else {
            seams.truncate(limit);
            trace_latency_phase(
                "repo_exposure_seam_limit",
                &format!("limit_{}_of_{}", seams.len(), bounded.total_unique),
                Duration::ZERO,
            );
            Some(SeamLimitInfo {
                analyzed: seams.len(),
                total: bounded.total_unique,
                source,
            })
        }
    });
    let evidence_started = Instant::now();
    trace_latency_phase(
        "evidence_for_seams",
        &format!("start_seams_{}", seams.len()),
        Duration::ZERO,
    );
    // The pass outlives evidence production because publication reads it;
    // it reuses the admission's grip context when one was built (Wave F2a).
    let pass = test_grip_evidence::EvidencePass::with_shared_context(&cached.index, shared_context);
    let evidence = pass.evidence_for(&seams);
    cancellation::checkpoint()?;
    let evidence_limitations = pass.limitations()?;
    cancellation::checkpoint()?;
    trace_latency_phase("evidence_for_seams", "ok", evidence_started.elapsed());
    let classify_started = Instant::now();
    #[cfg(test)]
    WORKSPACE_SEAMS_CLASSIFIED.with(|count| count.set(count.get() + seams.len()));
    let classified = classify_seams_owned_retaining(
        seams,
        evidence,
        super::witness::repo_adapter_input(limit_info.is_some()),
    );
    cancellation::checkpoint()?;
    trace_latency_phase("classify_seams", "ok", classify_started.elapsed());
    publish(
        &classified,
        limit_info.as_ref(),
        &lexical_fallback_files,
        &cached.index,
        &pass,
        bounded.total_unique,
    )?;
    cancellation::checkpoint()?;
    Ok((
        classified,
        limit_info,
        lexical_fallback_files,
        evidence_limitations,
    ))
}

#[derive(Clone, Debug)]
pub(crate) struct ScopedClassifiedSeamInventory {
    pub(crate) classified: Vec<ClassifiedSeam>,
    /// Complete evaluation count, independent of retained payload count.
    pub(crate) classified_seams_considered: usize,
    pub(crate) file_fact_cache: FileFactCacheStats,
    pub(crate) workspace_cache_key: super::seam_cache::RepoSeamCacheKey,
    pub(crate) total_rust_files: usize,
    pub(crate) total_production_files: usize,
    pub(crate) scoped_production_files: Vec<PathBuf>,
    /// Changed production files whose seams were actually extracted. A file
    /// the parser declined (nesting budget, parse error, non-UTF-8) is not
    /// listed here: its lexical fallback yields no seams, so absence of a
    /// seam in it is not evidence of resolution (#9301).
    pub(crate) changed_production_files: Vec<PathBuf>,
    /// Changed production files that fell back to lexical summarization.
    pub(crate) parser_declined_files: Vec<PathBuf>,
    pub(crate) immediate_caller_files: Vec<PathBuf>,
    /// Scoped seams left without evidence because the first
    /// [`DiffScopeEvidenceStages`] stage was sufficient; zero when
    /// every scoped seam was classified.
    pub(crate) unevaluated_seams: usize,
    /// Changed source files named by the diff that are not regular files
    /// in the working tree (#4586). Empty when every changed source file
    /// is on disk.
    pub(crate) absent_changed_files: Vec<PathBuf>,
    /// The repo-wide seam-limit fact, derived from the index this run already
    /// built (a count-only seam walk, no evidence or classification), exactly
    /// as the repo-wide inventory computes `limit_info`. `None` when this run
    /// was not asked for it or took the no-impact fast path (no index built);
    /// `Some(Err)` is an invalid seam-limit override.
    pub(crate) repo_seam_limit: Option<Result<Option<SeamLimitInfo>, String>>,
    /// Raw Rust bytes this invocation's corpus pass observed (#7357), recorded
    /// while each buffer was live and before parsing or any cache access. It is
    /// never replayed from a memory or persisted result: those paths attach
    /// the observations of the invocation that validated the corpus. Empty on
    /// the no-impact fast path, which reads no Rust content.
    pub(crate) consumed_sources: super::consumed_source::ConsumedRustSources,
    /// The evidence pass's own limitations (#13340): the one pass-wide
    /// `producer_failure` when its shared-table warm panicked (#11524) and
    /// every evaluated seam carries the opaque stand-in, else empty. Both the
    /// streamed and the non-streamed walk fill it. Such a result is one run's
    /// transient fault, so neither the process-wide nor the persisted layer
    /// stores it and a replayed result is always empty. No renderer reads it
    /// yet; each consumer slice projects it through the existing limitation
    /// vocabulary.
    pub(crate) evidence_limitations: Vec<AnalysisLimitation>,
}

impl ScopedClassifiedSeamInventory {
    /// The evidence pass failed closed, so this result must not be stored or
    /// replayed as complete.
    pub(crate) fn evidence_incomplete(&self) -> bool {
        !self.evidence_limitations.is_empty()
    }

    /// Fail closed for a scoped consumer that cannot render the pass-wide
    /// limitation (#13340); the same refusal as
    /// `ClassifiedSeamsReport::require_complete_evidence`.
    pub(crate) fn require_complete_evidence(&self, consumer: &str) -> Result<(), String> {
        refuse_failed_evidence(&self.evidence_limitations, consumer)
    }
}

/// Whole-workspace content read, file-fact index build, and oracle-policy
/// application for diff-scoped classification (#3862). One immutable
/// preparation serves every scope-local evaluation in a multi-scope
/// canonical-gap rerun.
pub(crate) struct PreparedDiffScopedClassifiedWorkspace {
    pub(crate) consumed_sources: super::consumed_source::ConsumedRustSources,
    cached: super::facts::CachedRustIndex,
    pub(crate) workspace_cache_key: super::seam_cache::RepoSeamCacheKey,
    pub(crate) total_rust_files: usize,
    pub(crate) total_production_files: usize,
    production_files: Vec<PathBuf>,
}

/// Whether scope-local inventory results include the shared preparation's
/// file-fact cache statistics (#3862).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum DiffScopedCacheStatsAttribution {
    Preparation,
    Omit,
}

/// Scope-local inputs for [`evaluate_diff_scoped_classified_seams_from_prepared`].
pub(crate) struct PreparedDiffScopedEvaluationInput<'a> {
    pub changed_files: &'a [PathBuf],
    pub changed_owner_names: &'a [String],
    pub absent_changed_files: Vec<PathBuf>,
    pub with_repo_seam_limit: bool,
    pub stages: Option<&'a DiffScopeEvidenceStages<'a>>,
    pub consumer: Option<(&'a mut dyn ScopedEvidenceConsumer, usize)>,
    pub cache_stats: DiffScopedCacheStatsAttribution,
}

impl<'a> PreparedDiffScopedEvaluationInput<'a> {
    pub(crate) fn canonical_gap_rerun_scope(
        changed_files: &'a [PathBuf],
        changed_owner_names: &'a [String],
        absent_changed_files: Vec<PathBuf>,
        cache_stats: DiffScopedCacheStatsAttribution,
    ) -> Self {
        Self {
            changed_files,
            changed_owner_names,
            absent_changed_files,
            with_repo_seam_limit: false,
            stages: None,
            consumer: None,
            cache_stats,
        }
    }
}

/// Two-stage evidence for the diff-scoped inventory.
///
/// Test-grip evidence costs tens of milliseconds per seam, and a diff
/// touching a large file plus its callers can scope thousands of seams
/// (#4292). A consumer whose result depends only on a known subset
/// names that subset as `first`; when `sufficient` accepts the
/// classified subset, the remaining seams are never evaluated. When it
/// declines, every scoped seam is classified exactly as without stages.
/// The analysis layer stays ignorant of why a subset is enough.
pub(crate) struct DiffScopeEvidenceStages<'a> {
    pub(crate) first: &'a dyn Fn(&RepoSeam) -> bool,
    pub(crate) sufficient: &'a dyn Fn(&[ClassifiedSeam]) -> bool,
    /// Canonical bytes naming every input `first` and `sufficient` depend on
    /// beyond the workspace itself (#9210). When set, the classified result
    /// may be reused for the same workspace cache key and the same identity;
    /// `None` never reuses. A caller whose predicates read anything not
    /// encoded here must leave this `None`.
    pub(crate) reuse: Option<&'a [u8]>,
}

/// Cache-backed inventory for one edited test file.
///
/// The whole workspace still contributes file facts and ownership context, but
/// only seams owned by functions directly called from the selected test file
/// receive fresh relation/evidence/classification work. This intentionally
/// recomputes selected edges after a test edit rather than serving an invalid
/// workspace-level classified-seam cache.
#[derive(Clone, Debug)]
pub(crate) struct TargetedTestClassifiedSeamInventory {
    pub(crate) classified: Vec<ClassifiedSeam>,
    pub(crate) selected_test_count: usize,
    pub(crate) direct_call_names: Vec<String>,
    pub(crate) file_fact_cache: FileFactCacheStats,
    pub(crate) workspace_cache_key: super::seam_cache::RepoSeamCacheKey,
}

/// Why a `--changed-test` selector could not name the seams to recompute.
/// The selector failures are named limitations for the rerun report
/// (RIPR-SPEC-0123); `Analysis` is a workspace failure the caller reports as
/// an error.
#[derive(Debug)]
pub(crate) enum TargetedTestInventoryError {
    Selector {
        kind: &'static str,
        message: String,
        selected_test_count: usize,
        /// The index was already built when the selector failed, so the
        /// report still discloses the cache work that ran.
        cache: Box<TargetedSelectorCacheEvidence>,
    },
    Analysis(String),
}

/// File-fact cache work completed before a changed-test selector failed.
#[derive(Clone, Debug)]
pub(crate) struct TargetedSelectorCacheEvidence {
    pub(crate) file_fact_cache: FileFactCacheStats,
    pub(crate) workspace_cache_key: super::seam_cache::RepoSeamCacheKey,
}

impl From<String> for TargetedTestInventoryError {
    fn from(message: String) -> Self {
        Self::Analysis(message)
    }
}

impl From<TargetedTestInventoryError> for String {
    fn from(error: TargetedTestInventoryError) -> Self {
        match error {
            TargetedTestInventoryError::Selector { message, .. }
            | TargetedTestInventoryError::Analysis(message) => message,
        }
    }
}

pub(crate) const CHANGED_TEST_UNRESOLVED: &str = "changed_test_unresolved";
pub(crate) const CHANGED_TEST_OWNER_UNRESOLVED: &str = "changed_test_owner_unresolved";
pub(crate) const CHANGED_TEST_OWNER_AMBIGUOUS: &str = "changed_test_owner_ambiguous";

pub(crate) fn inventory_changed_test_classified_seams_at_with_config_node(
    root: &Path,
    config: &RiprConfig,
    changed_test: &Path,
    test_node: Option<&str>,
) -> Result<TargetedTestClassifiedSeamInventory, TargetedTestInventoryError> {
    let rust_files = discover_analyzable_rust_corpus(root, config)
        .map_err(TargetedTestInventoryError::from)?
        .analyzable;
    let mut state = workspace_state_from_paths(root, config, rust_files);
    let mut cached = state
        .build_index_single_pass(config)
        .map_err(TargetedTestInventoryError::from)?;
    let workspace_cache_key = state.cache_key();
    let changed_test_key = inventory_scope_key(changed_test);
    let changed_test = normalized_inventory_path(changed_test);
    rust_index::apply_oracle_policy(&mut cached.index, config.oracles());
    let selector_limitation =
        |kind, message, selected_test_count| TargetedTestInventoryError::Selector {
            kind,
            message,
            selected_test_count,
            cache: Box::new(TargetedSelectorCacheEvidence {
                file_fact_cache: cached.file_fact_cache.clone(),
                workspace_cache_key: workspace_cache_key.clone(),
            }),
        };

    let selected_tests = cached
        .index
        .tests()
        .iter()
        .filter(|test| inventory_scope_key(&test.file) == changed_test_key)
        .filter(|test| test_node.is_none_or(|node| test.name == node))
        .collect::<Vec<_>>();
    if selected_tests.is_empty() {
        return Err(selector_limitation(
            CHANGED_TEST_UNRESOLVED,
            format!(
                "targeted rerun changed test `{}{}` did not resolve to a parsed test",
                changed_test,
                test_node.map_or(String::new(), |node| format!("::{node}"))
            ),
            0,
        ));
    }

    let direct_call_names = selected_tests
        .iter()
        .flat_map(|test| {
            test.calls
                .iter()
                .filter(move |call| call.name != test.name)
                .map(|call| call.name.trim())
        })
        .filter(|name| !name.is_empty())
        .map(str::to_string)
        .collect::<BTreeSet<_>>();
    if direct_call_names.is_empty() {
        return Err(selector_limitation(
            CHANGED_TEST_OWNER_UNRESOLVED,
            format!(
                "targeted rerun changed test `{changed_test}` has no direct owner-call selector"
            ),
            selected_tests.len(),
        ));
    }

    let syntax = super::classify::OwnerPinSyntax::default();
    let call_syntax = super::classify::TargetedCallSyntax::new(&cached.index);
    let mut candidate_functions = BTreeMap::new();
    let unresolved = |name: &str| {
        selector_limitation(
            CHANGED_TEST_OWNER_UNRESOLVED,
            format!(
                "targeted rerun changed test `{changed_test}` did not resolve direct production call identity `{name}`"
            ),
            selected_tests.len(),
        )
    };
    for test in &selected_tests {
        for call in call_syntax.occurrences(
            test,
            syntax.targeted_source_provenance_is_admitted(test, &cached.index),
            |line, name| {
                syntax.targeted_macro_binding_is_unambiguous(test, line, name, &cached.index)
            },
        ) {
            use super::classify::TargetedCallShape;
            use crate::analysis::facts::FunctionImplContext;
            let functions = cached
                .index
                .functions()
                .iter()
                .filter(|function| {
                    !function.source_role.is_evidence_role() && function.name == call.name
                })
                .collect::<Vec<_>>();
            if super::classify::targeted_name_is_alias(&cached.index, &call.name) {
                return Err(unresolved(&call.name));
            }
            let shape = call.shape;
            if matches!(shape, TargetedCallShape::Bare)
                && functions
                    .iter()
                    .filter(|function| matches!(function.impl_context, FunctionImplContext::Free))
                    .count()
                    > 1
            {
                return Err(selector_limitation(
                    CHANGED_TEST_OWNER_AMBIGUOUS,
                    format!(
                        "targeted rerun changed test `{changed_test}` has ambiguous direct production owner `{}`",
                        call.name
                    ),
                    selected_tests.len(),
                ));
            }
            let mut matching = Vec::new();
            for function in &functions {
                match (&shape, &function.impl_context) {
                    (TargetedCallShape::Bare, FunctionImplContext::Free) => {
                        if !super::classify::targeted_free_call_reaches_owner(
                            test,
                            function,
                            None,
                            &cached.index,
                            &syntax,
                        ) {
                            return Err(unresolved(&call.name));
                        }
                        matching.push(*function);
                    }
                    (
                        TargetedCallShape::Path { prefix, generic },
                        FunctionImplContext::Impl { self_type },
                    ) => {
                        let type_name = prefix.rsplit("::").next().unwrap_or(prefix);
                        if super::classify::targeted_type_name_is_unresolved(
                            test,
                            &cached.index,
                            type_name,
                        ) {
                            return Err(unresolved(&call.name));
                        }
                        if type_name != self_type {
                            // Parser-established different self types cannot own
                            // this call (e.g. BTreeMap::new versus Alpha::new).
                            continue;
                        }
                        if *generic
                            || !syntax.targeted_inherent_call_is_local(
                                test,
                                function,
                                prefix,
                                &cached.index,
                            )
                        {
                            return Err(unresolved(&call.name));
                        }
                        matching.push(*function);
                    }
                    (TargetedCallShape::Path { prefix, generic }, FunctionImplContext::Free) => {
                        if super::classify::call_text_may_call_free_function(&call.text, &call.name)
                        {
                            if *generic
                                || !super::classify::targeted_free_call_reaches_owner(
                                    test,
                                    function,
                                    Some(prefix),
                                    &cached.index,
                                    &syntax,
                                )
                            {
                                return Err(unresolved(&call.name));
                            }
                            matching.push(*function);
                        }
                    }
                    (TargetedCallShape::Unsupported, _) | (_, FunctionImplContext::Unknown) => {
                        return Err(unresolved(&call.name));
                    }
                    (TargetedCallShape::Bare, FunctionImplContext::Impl { .. }) => {}
                }
            }
            if matching.len() > 1 {
                return Err(selector_limitation(
                    CHANGED_TEST_OWNER_AMBIGUOUS,
                    format!(
                        "targeted rerun changed test `{changed_test}` has ambiguous direct production owner `{}`",
                        call.name
                    ),
                    selected_tests.len(),
                ));
            }
            for function in matching {
                candidate_functions.insert(function.id.0.replace('\\', "/"), function);
            }
        }
    }
    let matched_call_names = candidate_functions
        .values()
        .map(|function| function.name.clone())
        .collect::<BTreeSet<_>>();
    if matched_call_names.is_empty() {
        return Err(selector_limitation(
            CHANGED_TEST_OWNER_UNRESOLVED,
            format!(
                "targeted rerun changed test `{changed_test}` did not resolve a direct production owner"
            ),
            selected_tests.len(),
        ));
    }
    let production_files = candidate_functions
        .values()
        .map(|function| function.file.clone())
        .collect::<BTreeSet<_>>()
        .into_iter()
        .collect::<Vec<_>>();
    let (inventoried, shared_context) =
        inventory_seams_from_index_checked_with_context(&production_files, &cached.index)?;
    let seams = inventoried
        .into_iter()
        .filter(|seam| candidate_functions.contains_key(seam.owner()))
        .collect::<Vec<_>>();
    let (evidence, evidence_limitations) =
        test_grip_evidence::evidence_for_seams_reporting_failure_with_shared_context(
            &seams,
            &cached.index,
            shared_context,
        )?;
    require_complete_evidence(&evidence_limitations, "targeted test rerun")?;
    let classified =
        classify_seams_owned_retaining(seams, evidence, super::witness::repo_adapter_input(true));

    Ok(TargetedTestClassifiedSeamInventory {
        classified,
        selected_test_count: selected_tests.len(),
        direct_call_names: matched_call_names.into_iter().collect(),
        file_fact_cache: cached.file_fact_cache,
        workspace_cache_key,
    })
}

/// Kill-switch for the warm no-impact fast path (issue #3859, removal
/// control 12): `RIPR_NO_IMPACT_FAST_PATH=0` restores the
/// read-everything scoped path unconditionally. Any other value (or
/// unset) leaves the fast path eligible.
const NO_IMPACT_FAST_PATH_ENV: &str = "RIPR_NO_IMPACT_FAST_PATH";

/// Typed reason the warm no-impact fast path declined a diff (issue
/// #3859). Every reason runs the full conservative scoped path; the
/// reason is traced, never silent.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum NoImpactFallbackReason {
    ChangedRustSource,
    ChangedTestOrHarness,
    ChangedManifestOrConfig,
    ChangedSourceRoleAuthority,
    UnsupportedOrUnprovenChangeIdentity,
    MissingFingerprintMapping,
    IncompatibleWorkspaceIdentity,
    CorruptMetadata,
    CorpusChangedDuringResolution,
}

impl NoImpactFallbackReason {
    pub(crate) fn as_str(self) -> &'static str {
        match self {
            Self::ChangedRustSource => "changed_rust_source",
            Self::ChangedTestOrHarness => "changed_test_or_harness",
            Self::ChangedManifestOrConfig => "changed_manifest_or_config",
            Self::ChangedSourceRoleAuthority => "changed_source_role_authority",
            Self::UnsupportedOrUnprovenChangeIdentity => "unsupported_or_unproven_change_identity",
            Self::MissingFingerprintMapping => "missing_fingerprint_mapping",
            Self::IncompatibleWorkspaceIdentity => "incompatible_workspace_identity",
            Self::CorruptMetadata => "corrupt_metadata",
            Self::CorpusChangedDuringResolution => "corpus_changed_during_resolution",
        }
    }
}

/// Outcome of the warm no-impact probe (issue #3859). The
/// inventory is boxed: it outweighs the reason by two orders of
/// magnitude and the enum crosses the call boundary by value.
enum NoImpactOutcome {
    Fast(Box<ScopedClassifiedSeamInventory>),
    Declined(NoImpactFallbackReason),
}

fn no_impact_fast_path_disabled() -> bool {
    std::env::var(NO_IMPACT_FAST_PATH_ENV)
        .ok()
        .is_some_and(|value| value == "0")
}

/// Warm no-impact fast path (issue #3859). For a diff established not to
/// affect Rust seam/evidence semantics, rebuild the exact workspace
/// cache key from the admitted corpus fingerprint mapping and return
/// an empty scoped inventory without reading Rust source contents or
/// building the Rust index. Manifest reads still occur (source-role
/// context needs declared targets); Rust content reads, file-fact
/// recomputes, index construction, and semantic work are all zero.
///
/// Returns `Declined` with a typed reason for every ineligible input;
/// the caller traces the reason and runs the full conservative path.
/// Returns `Err` only when corpus discovery itself fails, matching the
/// full path's failure exactly.
fn try_no_impact_fast_path(
    root: &Path,
    config: &RiprConfig,
    changed_files: &[PathBuf],
    changed_owner_names: &[String],
) -> Result<NoImpactOutcome, String> {
    let fast_started = Instant::now();
    if changed_owner_names
        .iter()
        .any(|name| !name.trim().is_empty())
    {
        return Ok(NoImpactOutcome::Declined(
            NoImpactFallbackReason::ChangedRustSource,
        ));
    }
    // Discovery walks directories and stats files; it reads no file
    // contents. A discovery failure matches the full path's failure,
    // so propagate it rather than declining into an identical error.
    let corpus = scan_corpus_fingerprint(root, config)?;
    let rust_files = corpus.analyzable;
    let Some(fingerprint) = corpus.fingerprint else {
        // No stat field on this platform witnesses every content write
        // (issue #3848), so no signature is reusable evidence here.
        return Ok(NoImpactOutcome::Declined(
            NoImpactFallbackReason::UnsupportedOrUnprovenChangeIdentity,
        ));
    };
    let context = production_role_context(root, config, rust_files.iter().map(PathBuf::as_path));
    if let Some(reason) =
        no_impact_changed_path_fallback(changed_files, &rust_files, config, &context)
    {
        return Ok(NoImpactOutcome::Declined(reason));
    }
    let files_content_hash =
        match RepoCorpusFingerprintCache::at(root).lookup_detailed(root, &fingerprint) {
            CorpusFingerprintLookup::Hit(files_content_hash) => files_content_hash,
            CorpusFingerprintLookup::Missing => {
                return Ok(NoImpactOutcome::Declined(
                    NoImpactFallbackReason::MissingFingerprintMapping,
                ));
            }
            CorpusFingerprintLookup::Corrupt(_) => {
                return Ok(NoImpactOutcome::Declined(
                    NoImpactFallbackReason::CorruptMetadata,
                ));
            }
            CorpusFingerprintLookup::Incompatible(_) => {
                return Ok(NoImpactOutcome::Declined(
                    NoImpactFallbackReason::IncompatibleWorkspaceIdentity,
                ));
            }
        };
    let workspace_cache_key =
        workspace_key_inputs(root, config).cache_key(root, files_content_hash);
    let total_rust_files = rust_files.len();
    let total_production_files = rust_files
        .iter()
        .filter(|path| workspace::seeds_repo_seams(path, &context))
        .count();
    // The corpus may have moved between the scan and this point. A
    // re-stat is cheap (no content reads); any drift declines into the
    // full path rather than pairing the key with a changed corpus.
    if corpus_fingerprint(root, &rust_files).as_deref() != Some(fingerprint.as_str()) {
        return Ok(NoImpactOutcome::Declined(
            NoImpactFallbackReason::CorpusChangedDuringResolution,
        ));
    }
    trace_latency_phase(
        "diff_scoped_inventory",
        "no_impact_fast_path",
        fast_started.elapsed(),
    );
    Ok(NoImpactOutcome::Fast(Box::new(
        ScopedClassifiedSeamInventory {
            classified: Vec::new(),
            classified_seams_considered: 0,
            file_fact_cache: FileFactCacheStats::zero_work(),
            workspace_cache_key,
            total_rust_files,
            total_production_files,
            scoped_production_files: Vec::new(),
            changed_production_files: Vec::new(),
            parser_declined_files: Vec::new(),
            immediate_caller_files: Vec::new(),
            unevaluated_seams: 0,
            absent_changed_files: Vec::new(),
            repo_seam_limit: None,
            consumed_sources: Default::default(),
            evidence_limitations: Vec::new(),
        },
    )))
}

/// Path-only eligibility for the warm no-impact fast path (issue
/// #3859). Returns the typed fallback reason for the first changed
/// path that is a represented analysis input; `None` means no changed
/// path can affect Rust seam/evidence semantics.
///
/// This is deliberately not a `.rs`-only extension shortcut: changed
/// tests invalidate evidence, and manifest/config/source-role movement
/// widens conservatively, each with its own reason.
fn no_impact_changed_path_fallback(
    changed_files: &[PathBuf],
    rust_files: &[PathBuf],
    config: &RiprConfig,
    context: &workspace::SourceRoleContext,
) -> Option<NoImpactFallbackReason> {
    let corpus: BTreeSet<Vec<u8>> = rust_files
        .iter()
        .map(|path| inventory_scope_key(path))
        .collect();
    let as_set = |paths: &BTreeSet<PathBuf>| {
        paths
            .iter()
            .map(|path| inventory_scope_key(path))
            .collect::<BTreeSet<_>>()
    };
    let production_like = as_set(config.analysis().production_like_targets());
    let declared_tests = as_set(&context.declared_test_targets);
    let declared_benches = as_set(&context.declared_bench_targets);
    let harness_targets: BTreeSet<Vec<u8>> = config
        .analysis()
        .test_harnesses()
        .iter()
        .map(|registration| inventory_scope_key(registration.target.as_path()))
        .collect();
    let suppressions = normalized_inventory_path(config.suppressions().path());
    for changed in changed_files {
        let normalized = normalized_inventory_path(changed);
        let key = inventory_scope_key(changed);
        if corpus.contains(&key) {
            // Indexed corpus member: any change reaches the index or
            // its test-grip evidence, whatever the role.
            return Some(rust_change_reason(workspace::classify_with(
                Path::new(&normalized),
                context,
            )));
        }
        if production_like.contains(&key) {
            return Some(NoImpactFallbackReason::ChangedRustSource);
        }
        if harness_targets.contains(&key) {
            return Some(NoImpactFallbackReason::ChangedTestOrHarness);
        }
        // Declared target membership precedes the extension check: a
        // deleted declared test target is no longer in the corpus, yet
        // its role authority moved, which the extension branch alone
        // would report as an ordinary test change.
        if declared_tests.contains(&key) || declared_benches.contains(&key) {
            return Some(NoImpactFallbackReason::ChangedSourceRoleAuthority);
        }
        if is_rust_source_file_name(&normalized) {
            // Rust source outside the discovered corpus (deleted file,
            // ignored directory): the full path would still resolve
            // owners or roles against it, so never shortcut.
            return Some(rust_change_reason(workspace::classify_with(
                Path::new(&normalized),
                context,
            )));
        }
        if is_manifest_or_config_path(&normalized, &suppressions) {
            return Some(NoImpactFallbackReason::ChangedManifestOrConfig);
        }
    }
    None
}

/// Fallback reason for a changed Rust source path from its
/// source role. Only an explicit evidence role earns the test
/// reason; a fixture role the model will not vouch for fails closed
/// as source.
fn rust_change_reason(role: workspace::SourceRole) -> NoImpactFallbackReason {
    if role.seeds_production_findings() {
        NoImpactFallbackReason::ChangedRustSource
    } else {
        match role {
            workspace::SourceRole::TestEvidence
            | workspace::SourceRole::BenchEvidence
            | workspace::SourceRole::ExampleEvidence => {
                NoImpactFallbackReason::ChangedTestOrHarness
            }
            _ => NoImpactFallbackReason::ChangedRustSource,
        }
    }
}

/// Rust source by file name, case-insensitive: an uppercase `.RS`
/// must never slip past as a documentation edit.
fn is_rust_source_file_name(normalized: &str) -> bool {
    normalized
        .rsplit('/')
        .next()
        .unwrap_or_default()
        .rsplit('.')
        .next()
        .is_some_and(|extension| extension.eq_ignore_ascii_case("rs"))
}

/// Cargo manifest/lock/toolchain inputs plus the repository inputs the
/// workspace cache key derives from: `ripr.toml`, the test-intent
/// file, and the configured suppressions file.
fn is_manifest_or_config_path(normalized: &str, suppressions: &str) -> bool {
    if normalized == suppressions
        || normalized == crate::config::CONFIG_FILE_NAME
        || normalized == ".ripr/test_intent.toml"
    {
        return true;
    }
    if normalized.starts_with(".cargo/") {
        return true;
    }
    matches!(
        normalized.rsplit('/').next().unwrap_or_default(),
        "Cargo.toml" | "Cargo.lock" | "rust-toolchain" | "rust-toolchain.toml"
    )
}

pub(crate) fn inventory_diff_scoped_classified_seams_at_with_config(
    root: &Path,
    config: &RiprConfig,
    changed_files: &[PathBuf],
    changed_owner_names: &[String],
) -> Result<ScopedClassifiedSeamInventory, String> {
    inventory_diff_scoped_classified_seams_inner(
        root,
        config,
        DiffScopeInputs::canonical(changed_files, changed_owner_names),
        !no_impact_fast_path_disabled(),
        None,
        None,
    )
}

/// The diff-scoped inventory for a lookup that reads one seam by id (#13884):
/// the same scope and seam walk as
/// [`inventory_diff_scoped_classified_seams_at_with_config`] with no owner
/// names, but only the seam whose id is `seam_id` receives evidence and
/// classification. Evidence is per seam, so that seam's class and evidence
/// equal its entry in the whole-file result, and an id the file does not
/// hold yields no entry in either. Without this, a `--at` disclosure lookup
/// in a large file paid for classifying every other seam in that file.
pub(crate) fn inventory_diff_scoped_seam_at_with_config(
    root: &Path,
    config: &RiprConfig,
    changed_files: &[PathBuf],
    seam_id: &str,
) -> Result<ScopedClassifiedSeamInventory, String> {
    let identity = file_seam_guidance_reuse_identity(changed_files, seam_id);
    inventory_selected_guidance(root, config, changed_files, &identity, &|seam| {
        seam.id().as_str() == seam_id
    })
}

/// Evaluate the union of eligible stub choices once against the full evidence corpus.
pub(crate) fn inventory_stub_choices(
    root: &Path,
    config: &RiprConfig,
    file: &Path,
    choices: &BTreeSet<String>,
) -> Result<ScopedClassifiedSeamInventory, String> {
    let files = [file.to_path_buf()];
    if let Some(id) = choices.first().filter(|_| choices.len() == 1) {
        return inventory_diff_scoped_seam_at_with_config(root, config, &files, id);
    }
    let mut identity = b"stub-choice-guidance-v1\0".to_vec();
    identity.extend_from_slice(file.as_os_str().as_encoded_bytes());
    identity.push(0);
    for id in choices {
        identity.extend_from_slice(&id.len().to_le_bytes());
        identity.extend_from_slice(id.as_bytes());
    }
    inventory_selected_guidance(root, config, &files, &identity, &|seam| {
        choices.contains(seam.id().as_str())
    })
}

fn inventory_selected_guidance(
    root: &Path,
    config: &RiprConfig,
    changed_files: &[PathBuf],
    identity: &[u8],
    first: &dyn Fn(&RepoSeam) -> bool,
) -> Result<ScopedClassifiedSeamInventory, String> {
    let stages = DiffScopeEvidenceStages {
        first,
        sufficient: &|_| true,
        reuse: None,
    };
    let mut inputs = DiffScopeInputs::canonical(changed_files, &[]);
    inputs.complete_scope_reuse = Some(identity);
    inventory_diff_scoped_classified_seams_inner(
        root,
        config,
        inputs,
        !no_impact_fast_path_disabled(),
        Some(&stages),
        None,
    )
}

/// Disjoint from the whole-file guidance and staged/bound identities: binds
/// the native bytes of every scoped file (as `file_guidance_reuse_identity`
/// does) and the selected seam id.
fn file_seam_guidance_reuse_identity(files: &[PathBuf], seam_id: &str) -> Vec<u8> {
    let mut identity = b"file-seam-guidance-v1-lossless-key\0".to_vec();
    for file in files {
        identity.extend_from_slice(file.as_os_str().as_encoded_bytes());
        identity.push(0);
    }
    identity.push(1);
    identity.extend_from_slice(seam_id.as_bytes());
    identity
}

/// Complete canonical inventory for one file's stub guidance (#11358).
/// Only result reuse differs from the ordinary diff-scoped wrapper: every
/// scoped seam is classified against the full workspace evidence, with no
/// staged filtering, caller expansion, or repo-wide seam-limit computation.
/// The full content/configuration key and source revalidation still govern
/// both memory and disk hits; an unavailable cache falls back to that same work.
pub(crate) fn inventory_file_guidance_at_with_config(
    root: &Path,
    config: &RiprConfig,
    file: &Path,
) -> Result<ScopedClassifiedSeamInventory, String> {
    let changed = [file.to_path_buf()];
    let identity = file_guidance_reuse_identity(file);
    let mut inputs = DiffScopeInputs::canonical(&changed, &[]);
    inputs.complete_scope_reuse = Some(&identity);
    inventory_diff_scoped_classified_seams_inner(
        root,
        config,
        inputs,
        !no_impact_fast_path_disabled(),
        None,
        None,
    )
}

/// Disjoint from staged/bound identities. Preserve the exact native path
/// spelling: a literal backslash on Unix must not alias a directory separator.
/// Equivalent spellings may conservatively miss; neither scope normalization
/// nor lossy display text owns this cache key. The workspace key separately
/// binds the root, analyzer, configuration and complete consumed corpus.
fn file_guidance_reuse_identity(file: &Path) -> Vec<u8> {
    let mut identity = b"file-guidance-v3-lossless-key\0".to_vec();
    identity.extend_from_slice(file.as_os_str().as_encoded_bytes());
    identity
}

/// Whether a seam can be named by a changed finding's gap: it sits in a
/// changed file, or its owner is exactly a changed gap owner. Every
/// seam-to-finding join the card binding and the shared repair validator run
/// keys on the finding's file and owner (`finding_for_seam`,
/// `resolve_repair_subject_in`), so a seam outside this set can bind no item.
fn seam_can_bind_changed_gap(
    seam: &RepoSeam,
    changed_file_keys: &BTreeSet<Vec<u8>>,
    changed_owner_names: &BTreeSet<&str>,
) -> bool {
    changed_file_keys.contains(&inventory_scope_key(seam.file()))
        || changed_owner_names.contains(seam.owner())
}

/// Canonical reuse identity for [`inventory_diff_scoped_bound_seams_at_with_config`]:
/// the exact changed-file scope keys and owner names its first stage reads.
fn bound_seams_reuse_identity(
    changed_file_keys: &BTreeSet<Vec<u8>>,
    changed_owner_names: &BTreeSet<&str>,
) -> Vec<u8> {
    let mut identity = b"bound-seams-v2-limit".to_vec();
    for key in changed_file_keys {
        identity.push(0);
        identity.extend_from_slice(key);
    }
    identity.push(1);
    for owner in changed_owner_names {
        identity.push(0);
        identity.extend_from_slice(owner.as_bytes());
    }
    identity
}

/// The diff-scoped inventory for a consumer that binds seams to changed
/// findings (the MCP refresh, #9210): only seams in the changed files or
/// owned by a changed gap receive evidence, because no other seam can bind a
/// finding. Caller-file seams widen the scope but are never evaluated, and
/// are counted in `unevaluated_seams`. The classified result is reused for an
/// identical workspace cache key, changed-file set and owner set.
pub(crate) fn inventory_diff_scoped_bound_seams_at_with_config(
    root: &Path,
    config: &RiprConfig,
    changed_files: &[PathBuf],
    changed_owner_names: &[String],
) -> Result<ScopedClassifiedSeamInventory, String> {
    let changed_file_keys = changed_files
        .iter()
        .map(|path| inventory_scope_key(path))
        .collect::<BTreeSet<_>>();
    let owner_names = changed_owner_names
        .iter()
        .map(String::as_str)
        .collect::<BTreeSet<_>>();
    let identity = bound_seams_reuse_identity(&changed_file_keys, &owner_names);
    let first = |seam: &RepoSeam| seam_can_bind_changed_gap(seam, &changed_file_keys, &owner_names);
    let stages = DiffScopeEvidenceStages {
        first: &first,
        sufficient: &|_| true,
        reuse: Some(&identity),
    };
    inventory_diff_scoped_classified_seams_inner(
        root,
        config,
        DiffScopeInputs {
            changed_files,
            changed_owner_names,
            generated_context: None,
            with_repo_seam_limit: true,
            complete_scope_reuse: None,
        },
        !no_impact_fast_path_disabled(),
        Some(&stages),
        None,
    )
}

/// Small process-wide reuse of staged diff-scoped results (#9210). The key is
/// the full workspace cache key (corpus content, config, manifests, toolchain,
/// analyzer identity) plus the caller's predicate identity, so any workspace
/// change misses. Only complete, reusable-key results are stored.
mod bound_inventory_reuse {
    use super::{RepoSeamCacheKey, ScopedClassifiedSeamInventory};
    use std::collections::VecDeque;
    use std::sync::Mutex;

    const CAPACITY: usize = 4;

    type Entry = (RepoSeamCacheKey, Vec<u8>, ScopedClassifiedSeamInventory);

    static ENTRIES: Mutex<VecDeque<Entry>> = Mutex::new(VecDeque::new());

    #[cfg(test)]
    std::thread_local! {
        static ON_HIT: std::cell::RefCell<Option<Box<dyn FnOnce()>>> =
            const { std::cell::RefCell::new(None) };
    }

    /// Run `hook` once, inside the next lookup that hits. Tests use it to
    /// cancel after every earlier checkpoint and before the hit returns.
    #[cfg(test)]
    pub(super) fn on_next_hit(hook: Box<dyn FnOnce()>) {
        ON_HIT.with(|slot| *slot.borrow_mut() = Some(hook));
    }

    /// Drop one entry, so a test can model a new process that has only the
    /// persisted layer. Targeted, because the store is process-wide and other
    /// tests run concurrently with their own keys.
    #[cfg(test)]
    pub(super) fn forget(key: &RepoSeamCacheKey, identity: &[u8]) {
        if let Ok(mut entries) = ENTRIES.lock() {
            entries.retain(|(entry_key, entry_identity, _)| {
                !(entry_key == key && entry_identity == identity)
            });
        }
    }

    pub(super) fn lookup(
        key: &RepoSeamCacheKey,
        identity: &[u8],
    ) -> Option<ScopedClassifiedSeamInventory> {
        let entries = ENTRIES.lock().ok()?;
        let hit = entries
            .iter()
            .find(|(entry_key, entry_identity, _)| entry_key == key && entry_identity == identity)
            .map(|(_, _, inventory)| inventory.clone());
        #[cfg(test)]
        if hit.is_some()
            && let Some(hook) = ON_HIT.with(|slot| slot.borrow_mut().take())
        {
            hook();
        }
        hit
    }

    pub(super) fn store(
        key: &RepoSeamCacheKey,
        identity: &[u8],
        inventory: &ScopedClassifiedSeamInventory,
    ) {
        // #13340: a fail-closed walk is one run's transient fault; replaying
        // it would pin the stand-in for every later refresh of this key.
        if inventory.evidence_incomplete() {
            return;
        }
        let Ok(mut entries) = ENTRIES.lock() else {
            return;
        };
        entries.retain(|(entry_key, entry_identity, _)| {
            !(entry_key == key && entry_identity == identity)
        });
        if entries.len() >= CAPACITY {
            entries.pop_front();
        }
        // A stored result never carries observations: the next reader attaches
        // its own invocation's carrier.
        let mut stored = inventory.clone();
        stored.consumed_sources = Default::default();
        entries.push_back((key.clone(), identity.to_vec(), stored));
    }
}

/// Cross-process persistence of the staged diff-scoped result (#9899), behind
/// the same key and predicate identity as [`bound_inventory_reuse`]. A fresh
/// `ripr mcp --stdio` process on an unchanged workspace otherwise rebuilds the
/// evidence context and re-evaluates every bindable seam. Every failure is a
/// miss: the caller computes exactly what it computed without this layer.
mod persisted_bound_inventory {
    use super::{
        FileFactCacheStats, RepoSeamCacheKey, ScopedClassifiedSeamInventory, SeamLimitInfo,
        claim_base_untrusted_reason_emission, trace_latency_phase,
    };
    use crate::analysis::seam_cache::{
        CacheLoad, CachedSeamLimitInfo, PersistedScopedInventory, PersistedSeamLimit,
        RepoScopedInventoryCache,
    };
    use std::time::Duration;

    /// A verified persisted result for exactly this key and identity.
    pub(super) fn lookup(
        cache: &RepoScopedInventoryCache,
        key: &RepoSeamCacheKey,
        identity: &[u8],
    ) -> Option<ScopedClassifiedSeamInventory> {
        match cache.load(key, identity) {
            // #13340: an entry written by code before the fix may hold a
            // fail-closed walk; it is a miss, never a complete replay.
            CacheLoad::Hit(persisted)
                if persisted.classified.iter().any(|seam| {
                    crate::analysis::test_grip_evidence::is_incomplete_stand_in(&seam.evidence)
                }) =>
            {
                trace_latency_phase(
                    "diff_scoped_inventory",
                    "persisted_result_stand_in_ignored",
                    Duration::ZERO,
                );
                None
            }
            CacheLoad::Hit(persisted) => Some(from_persisted(persisted, key)),
            CacheLoad::Miss => None,
            CacheLoad::CorruptIgnored { reason } => {
                trace_latency_phase(
                    "diff_scoped_inventory",
                    "persisted_result_corrupt_ignored",
                    Duration::ZERO,
                );
                if claim_base_untrusted_reason_emission(&reason) {
                    eprintln!("ripr: scoped inventory cache entry ignored ({reason})");
                }
                None
            }
        }
    }

    pub(super) fn store(
        cache: &RepoScopedInventoryCache,
        key: &RepoSeamCacheKey,
        identity: &[u8],
        inventory: &ScopedClassifiedSeamInventory,
    ) {
        // #13340: never persist a fail-closed walk; see `bound_inventory_reuse`.
        if inventory.evidence_incomplete() {
            trace_latency_phase(
                "diff_scoped_inventory",
                "persisted_result_skipped_evidence_incomplete",
                Duration::ZERO,
            );
            return;
        }
        // An invalid seam-limit override is an error fact of this run, not a
        // result to replay: leave it uncached.
        let repo_seam_limit = match &inventory.repo_seam_limit {
            None => PersistedSeamLimit::NotComputed,
            Some(Ok(limit)) => {
                PersistedSeamLimit::Computed(limit.as_ref().map(|info| CachedSeamLimitInfo {
                    analyzed: info.analyzed,
                    total: info.total,
                    source: info.source.clone(),
                }))
            }
            Some(Err(_)) => return,
        };
        let persisted = PersistedScopedInventory {
            classified: inventory.classified.clone(),
            classified_seams_considered: inventory.classified_seams_considered,
            total_rust_files: inventory.total_rust_files,
            total_production_files: inventory.total_production_files,
            scoped_production_files: inventory.scoped_production_files.clone(),
            changed_production_files: inventory.changed_production_files.clone(),
            parser_declined_files: inventory.parser_declined_files.clone(),
            immediate_caller_files: inventory.immediate_caller_files.clone(),
            unevaluated_seams: inventory.unevaluated_seams,
            repo_seam_limit,
        };
        if cache.store(key, identity, persisted).is_err() {
            trace_latency_phase(
                "diff_scoped_inventory",
                "persisted_result_store_failed",
                Duration::ZERO,
            );
        }
    }

    fn from_persisted(
        persisted: PersistedScopedInventory,
        key: &RepoSeamCacheKey,
    ) -> ScopedClassifiedSeamInventory {
        let repo_seam_limit = match persisted.repo_seam_limit {
            PersistedSeamLimit::NotComputed => None,
            PersistedSeamLimit::Computed(limit) => Some(Ok(limit.map(|info| SeamLimitInfo {
                analyzed: info.analyzed,
                total: info.total,
                source: info.source,
            }))),
        };
        ScopedClassifiedSeamInventory {
            classified: persisted.classified,
            classified_seams_considered: persisted.classified_seams_considered,
            // No index was built on this path, so there were no file-fact
            // lookups to count.
            file_fact_cache: FileFactCacheStats::default(),
            workspace_cache_key: key.clone(),
            total_rust_files: persisted.total_rust_files,
            total_production_files: persisted.total_production_files,
            scoped_production_files: persisted.scoped_production_files,
            changed_production_files: persisted.changed_production_files,
            parser_declined_files: persisted.parser_declined_files,
            immediate_caller_files: persisted.immediate_caller_files,
            unevaluated_seams: persisted.unevaluated_seams,
            absent_changed_files: Vec::new(),
            repo_seam_limit,
            // Never replayed: the caller attaches this invocation's carrier.
            consumed_sources: Default::default(),
            // A failed-closed result is never stored, so none is replayed.
            evidence_limitations: Vec::new(),
        }
    }
}

/// The current change's classified seams and canonical missing-file coverage.
#[derive(Debug)]
pub(crate) struct ClassifiedChangeReport {
    pub(crate) classified: Vec<ClassifiedSeam>,
    pub(crate) absent_file_limitations: Vec<AnalysisLimitation>,
    /// The evidence pass's own limitations (#13340), kept apart from
    /// `absent_file_limitations`: a pass-wide failure is not an absent file,
    /// and pilot must not render it under that coverage disclosure.
    pub(crate) evidence_limitations: Vec<AnalysisLimitation>,
}

/// Classify the seams in `changed_files` (root-relative) for which
/// `on_change` holds, and only those: the other seams in those files get no
/// evidence. No owner names are passed, so no caller files join the scope.
/// Pilot uses it when the repo inventory's seam limit cut the current
/// change's seams (#6943): the cached inventory stays diff-independent and
/// the change is classified on its own. The no-impact fast path is skipped:
/// pilot asks only after the limit fired on a change with Rust files, where
/// it would decline anyway.
/// `changed_paths` retains the full diff context, including absent changed
/// vendor markers; `changed_files` remains the Rust classification scope.
pub(crate) fn classify_seams_in_files_at_with_config(
    root: &Path,
    config: &RiprConfig,
    changed_files: &[PathBuf],
    changed_paths: &[PathBuf],
    on_change: &dyn Fn(&RepoSeam) -> bool,
) -> Result<ClassifiedChangeReport, String> {
    cancellation::checkpoint()?;
    // Observe admission at entry, before classification: a file restored later
    // must not clear an absence caveat for this classification's earlier scope.
    // The shared owner also retains bounded path-less disclosure on refusal.
    let absent_file_limitations =
        absent_changed_rust_file_limitations(root, config, changed_paths)?;
    cancellation::checkpoint()?;
    let stages = DiffScopeEvidenceStages {
        first: on_change,
        sufficient: &|_| true,
        reuse: None,
    };
    inventory_diff_scoped_classified_seams_inner(
        root,
        config,
        DiffScopeInputs {
            changed_files,
            changed_owner_names: &[],
            generated_context: Some(changed_paths),
            with_repo_seam_limit: false,
            complete_scope_reuse: None,
        },
        false,
        Some(&stages),
        None,
    )
    .map(|inventory| ClassifiedChangeReport {
        classified: inventory.classified,
        absent_file_limitations,
        evidence_limitations: inventory.evidence_limitations,
    })
}

/// The changed Rust files (root-relative) that diff analysis covers but the
/// repo seam inventory leaves out by design (#6944): Cargo build scripts and
/// repository automation. Crate roots declared outside `src` are in the
/// inventory (#16045), so they are not named. Roles come
/// from the context the inventory and `ripr check` build, over the changed
/// files only: a file's build script, declared roots and module directories
/// come from its own package's manifest, so the rest of the corpus adds
/// nothing. As in `ripr check`, generated files are dropped and a file no
/// module tree reaches (#4435) is not named. The module-graph pass, which
/// can read the whole corpus, runs only for files that could still be
/// diff-only.
pub(crate) fn diff_only_rust_files(
    root: &Path,
    config: &RiprConfig,
    changed_paths: &[PathBuf],
) -> Vec<(PathBuf, workspace::DiffOnlySource)> {
    let generated = super::language::GeneratedRustSources::for_changed_paths(
        root,
        &config.languages().rust,
        changed_paths.iter().map(PathBuf::as_path),
    );
    // Only files `ripr check` can index, by the shared worktree admission:
    // a changed path missing from the working tree (sparse checkout, deleted
    // since the diff), a symlink, or a file below a symlinked directory is
    // refused by Rust discovery, so check has no probes for it either.
    let candidates = changed_paths
        .iter()
        .filter(|path| super::language::route(path) == Some(super::language::LanguageId::Rust))
        .filter(|path| workspace::worktree_contains_regular_source_file(root, path))
        .filter(|path| !generated.contains(path))
        .collect::<Vec<_>>();
    if candidates.is_empty() {
        return Vec::new();
    }
    let mut context =
        production_role_context(root, config, candidates.iter().map(|path| path.as_path()));
    let candidates = candidates
        .into_iter()
        .filter(|path| workspace::may_be_diff_only_source(path, &context))
        .collect::<Vec<_>>();
    if candidates.is_empty() {
        return Vec::new();
    }
    workspace::apply_module_graph_evidence(
        root,
        &mut context,
        candidates.iter().map(|path| path.as_path()),
    );
    candidates
        .into_iter()
        .filter_map(|path| {
            workspace::diff_only_source(path, &context).map(|source| (path.clone(), source))
        })
        .collect()
}

/// Admits a test by `(file, header line)`; see [`SecondStageScope`].
pub(crate) type RelationPoolPredicate<'s> = Box<dyn Fn(&Path, usize) -> bool + 's>;

/// How a consumer narrows the second stage (#12940). A remaining seam is
/// evaluated when `keep_without_relation` accepts it, or when it relates to
/// a test that `relation_pool` admits. Every other seam must be one the
/// consumer provably discards whatever its evidence says.
pub(crate) struct SecondStageScope<'s> {
    /// Seam-only predicate, decided without related-test evidence.
    pub(crate) keep_without_relation: Box<dyn Fn(&RepoSeam) -> bool + Sync + 's>,
    /// Admits a test by `(file, header line)` when a seam related to it may
    /// still be kept. Relation lookups run only against admitted tests, so a
    /// small pool keeps the narrowing cheap.
    pub(crate) relation_pool: RelationPoolPredicate<'s>,
    /// Which relation reasons to a pool test keep a seam. Must accept every
    /// reason through which the consumer could still keep the seam.
    pub(crate) counts_relation: fn(test_grip_evidence::RelationReason) -> bool,
    /// False when the pool may be too large for per-seam lookups: any
    /// admitted test then keeps every seam, as if all were related.
    pub(crate) relation_lookup: bool,
}

/// A bounded consumer of classified windows. Implementations retain their
/// result payloads independently from the complete evaluation denominator.
pub(crate) trait ScopedEvidenceConsumer {
    fn in_first_stage(&self, seam: &RepoSeam) -> bool;
    fn observe(&mut self, ordinal: usize, entry: ClassifiedSeam) -> Result<(), String>;
    fn first_stage_sufficient(&self) -> bool;
    fn retained_payloads(&self) -> usize;
    /// Narrows the second stage after the first stage ran and was not
    /// sufficient; see [`SecondStageScope`]. `None` evaluates every
    /// remaining seam.
    fn second_stage_scope(&self) -> Option<SecondStageScope<'_>> {
        None
    }
}

const DEFAULT_REVIEW_EVIDENCE_WINDOW: usize = 32;
const MAX_REVIEW_EVIDENCE_WINDOW: usize = 256;

fn review_evidence_window_size() -> Result<usize, String> {
    match std::env::var("RIPR_REVIEW_EVIDENCE_WINDOW_SIZE") {
        Ok(value) => value.parse::<usize>().ok()
            .filter(|size| (1..=MAX_REVIEW_EVIDENCE_WINDOW).contains(size))
            .ok_or_else(|| format!("RIPR_REVIEW_EVIDENCE_WINDOW_SIZE must be between 1 and {MAX_REVIEW_EVIDENCE_WINDOW}; set it to a whole number in that range, or unset it to use the default of {DEFAULT_REVIEW_EVIDENCE_WINDOW}")),
        Err(std::env::VarError::NotPresent) => Ok(DEFAULT_REVIEW_EVIDENCE_WINDOW),
        Err(error) => Err(format!("invalid RIPR_REVIEW_EVIDENCE_WINDOW_SIZE: {error}; set it to a whole number from 1 to {MAX_REVIEW_EVIDENCE_WINDOW}, or unset it to use the default of {DEFAULT_REVIEW_EVIDENCE_WINDOW}")),
    }
}

pub(crate) fn inventory_diff_scoped_streamed_seams_at_with_config(
    root: &Path,
    config: &RiprConfig,
    changed_files: &[PathBuf],
    changed_owner_names: &[String],
    consumer: &mut dyn ScopedEvidenceConsumer,
) -> Result<ScopedClassifiedSeamInventory, String> {
    inventory_diff_scoped_streamed_seams_with_optional_prepared(
        root,
        config,
        changed_files,
        changed_owner_names,
        consumer,
        None,
    )
}

/// Diff-scoped streamed inventory with an optional prepared workspace (#4692).
/// When `prepared` is `Some`, the workspace index is not built again.
pub(crate) fn inventory_diff_scoped_streamed_seams_with_optional_prepared(
    root: &Path,
    config: &RiprConfig,
    changed_files: &[PathBuf],
    changed_owner_names: &[String],
    consumer: &mut dyn ScopedEvidenceConsumer,
    prepared: Option<&PreparedDiffScopedClassifiedWorkspace>,
) -> Result<ScopedClassifiedSeamInventory, String> {
    if let Some(prepared) = prepared {
        let absent_changed_files = workspace::changed_source_files_absent_from_worktree(
            root,
            changed_files.iter().map(PathBuf::as_path),
        );
        return evaluate_diff_scoped_classified_seams_from_prepared(
            prepared,
            PreparedDiffScopedEvaluationInput {
                changed_files,
                changed_owner_names,
                absent_changed_files,
                with_repo_seam_limit: false,
                stages: None,
                consumer: Some((consumer, review_evidence_window_size()?)),
                cache_stats: DiffScopedCacheStatsAttribution::Omit,
            },
        );
    }
    inventory_diff_scoped_classified_seams_inner(
        root,
        config,
        DiffScopeInputs::canonical(changed_files, changed_owner_names),
        !no_impact_fast_path_disabled(),
        None,
        Some((consumer, review_evidence_window_size()?)),
    )
}

#[cfg(test)]
fn classify_scoped_seams_streamed(
    seams: &[RepoSeam],
    index: &RustIndex,
    consumer: &mut dyn ScopedEvidenceConsumer,
    window_size: usize,
) -> Result<(usize, usize, Vec<AnalysisLimitation>), String> {
    classify_scoped_seams_streamed_with_shared_context(seams, index, consumer, window_size, None)
}

fn classify_scoped_seams_streamed_with_shared_context<'index>(
    seams: &[RepoSeam],
    index: &'index RustIndex,
    consumer: &mut dyn ScopedEvidenceConsumer,
    window_size: usize,
    shared_context: Option<test_grip_evidence::CompactGripContext<'index>>,
) -> Result<(usize, usize, Vec<AnalysisLimitation>), String> {
    if window_size == 0 || window_size > MAX_REVIEW_EVIDENCE_WINDOW {
        return Err("invalid review evidence window size".into());
    }
    #[cfg(test)]
    source_lifetime_probe::observe_evidence_boundary();
    let pass = test_grip_evidence::EvidencePass::with_shared_context(index, shared_context);
    cancellation::checkpoint()?;
    let mut first = Vec::new();
    let mut rest = Vec::new();
    for (ordinal, seam) in seams.iter().enumerate() {
        if consumer.in_first_stage(seam) {
            first.push(ordinal);
        } else {
            rest.push(ordinal);
        }
    }
    let mut evaluated = classify_evidence_windows(seams, &first, &pass, consumer, window_size)?;
    if consumer.first_stage_sufficient() {
        trace_latency_phase(
            "evidence_for_seams",
            "review_scope_first_stage_sufficient",
            Duration::ZERO,
        );
        return Ok((evaluated, rest.len(), pass.limitations()?));
    }
    // Skipped seams are not counted as unevaluated: the consumer proved it
    // would discard them, so no scoped result can depend on them.
    if let Some(scope) = consumer.second_stage_scope() {
        rest = narrow_second_stage(seams, rest, &pass, &scope)?;
    }
    evaluated = evaluated
        .checked_add(classify_evidence_windows(
            seams,
            &rest,
            &pass,
            consumer,
            window_size,
        )?)
        .ok_or("review evidence evaluation count overflow")?;
    cancellation::checkpoint()?;
    Ok((evaluated, 0, pass.limitations()?))
}

/// The remaining ordinals `scope` keeps (#12940). The pool is the tests a
/// kept seam may relate to; a seam the seam-only predicate rejects survives
/// only through a relation to a pool test.
fn narrow_second_stage(
    seams: &[RepoSeam],
    rest: Vec<usize>,
    pass: &test_grip_evidence::EvidencePass<'_>,
    scope: &SecondStageScope<'_>,
) -> Result<Vec<usize>, String> {
    let before = rest.len();
    let started = std::time::Instant::now();
    let pool = pass.related_test_pool(|file, line| (scope.relation_pool)(file, line));
    if !scope.relation_lookup && !pool.is_empty() {
        trace_latency_phase(
            "evidence_for_seams",
            &format!("second_stage_unnarrowed_pool_{}_rest_{before}", pool.len()),
            started.elapsed(),
        );
        return Ok(rest);
    }
    let keep_without_relation = &scope.keep_without_relation;
    let keep = pass.seams_kept_by_scope(
        seams,
        &rest,
        |seam| keep_without_relation(seam),
        &pool,
        scope.counts_relation,
    );
    cancellation::checkpoint()?;
    let kept = rest
        .into_iter()
        .zip(keep)
        .filter_map(|(ordinal, kept)| kept.then_some(ordinal))
        .collect::<Vec<_>>();
    trace_latency_phase(
        "evidence_for_seams",
        &format!(
            "second_stage_narrowed_pool_{}_rest_{before}_kept_{}",
            pool.len(),
            kept.len()
        ),
        started.elapsed(),
    );
    Ok(kept)
}

fn classify_evidence_windows(
    seams: &[RepoSeam],
    ordinals: &[usize],
    pass: &test_grip_evidence::EvidencePass<'_>,
    consumer: &mut dyn ScopedEvidenceConsumer,
    window_size: usize,
) -> Result<usize, String> {
    let mut evaluated = 0usize;
    for window in ordinals.chunks(window_size) {
        cancellation::checkpoint()?;
        let window_seams = window
            .iter()
            .map(|ordinal| seams[*ordinal].clone())
            .collect::<Vec<_>>();
        let evidence = pass.evidence_for(&window_seams);
        cancellation::checkpoint()?;
        let classified = seam_classification::classify_seams_owned(window_seams, evidence);
        if classified.len() != window.len() {
            return Err(
                "review evidence window is incomplete; no complete guidance is available".into(),
            );
        }
        for (ordinal, entry) in window.iter().copied().zip(classified) {
            if entry.seam.id() != seams[ordinal].id() {
                return Err("review evidence window identity mismatch".into());
            }
            consumer.observe(ordinal, entry)?;
        }
        evaluated = evaluated
            .checked_add(window.len())
            .ok_or("review evidence evaluation count overflow")?;
        pass.clear_window_memos();
        trace_latency_phase(
            "review_evidence_window",
            &format!(
                "evaluated_{evaluated}_window_{}_retained_{}",
                window.len(),
                consumer.retained_payloads()
            ),
            Duration::ZERO,
        );
        // No partially completed window can cross the caller's cancellation
        // boundary as a complete aggregate, even after its payloads were moved.
        cancellation::checkpoint()?;
    }
    Ok(evaluated)
}

/// Changed subjects plus optional diff-bound generated-source context for pilot.
struct DiffScopeInputs<'a> {
    changed_files: &'a [PathBuf],
    changed_owner_names: &'a [String],
    generated_context: Option<&'a [PathBuf]>,
    /// Also derive the repo-wide seam-limit fact from the built index.
    with_repo_seam_limit: bool,
    /// Explicit opt-in for exact-path reuse of a canonical file scope (whole,
    /// or one selected seam of it), independently of the two-stage consumer.
    /// Its identity must bind the exact scope and seam selection.
    complete_scope_reuse: Option<&'a [u8]>,
}

impl<'a> DiffScopeInputs<'a> {
    fn canonical(changed_files: &'a [PathBuf], changed_owner_names: &'a [String]) -> Self {
        Self {
            changed_files,
            changed_owner_names,
            generated_context: None,
            with_repo_seam_limit: false,
            complete_scope_reuse: None,
        }
    }
}

pub(crate) fn prepare_diff_scoped_classified_workspace(
    root: &Path,
    config: &RiprConfig,
    generated_context: Option<&[PathBuf]>,
) -> Result<PreparedDiffScopedClassifiedWorkspace, String> {
    // Single-pass build (#8643) is not gated here: this entry point
    // attempts no classified/count cache load before the build (the
    // reuse lookups in `inventory_diff_scoped_classified_seams_inner`
    // run before `prepare_diff_scoped_classified_workspace_from_state`
    // with their own two-pass state, and pass `single_pass = false`
    // when reuse was requested), so no warm cache hit can be made to
    // pay for this build and the hashing read would be purely
    // redundant. Same justification for the changed-test entry point
    // above, which also loads no cache keyed by the workspace key
    // before building.
    let state = if let Some(paths) = generated_context {
        let (corpus, _) = discover_analyzable_rust_corpus_for_changed_paths(root, config, paths)?;
        workspace_state_from_paths(root, config, corpus.analyzable)
    } else {
        let rust_files = discover_analyzable_rust_corpus(root, config)?.analyzable;
        workspace_state_from_paths(root, config, rust_files)
    };
    prepare_diff_scoped_classified_workspace_from_state(state, config, true)
}

fn prepare_diff_scoped_classified_workspace_from_state(
    mut state: OwnedWorkspaceState,
    config: &RiprConfig,
    single_pass: bool,
) -> Result<PreparedDiffScopedClassifiedWorkspace, String> {
    cancellation::checkpoint()?;
    let total_rust_files = state.files.len();
    let production_files = production_files_from_state_with_role(&state, config);
    let total_production_files = production_files.len();
    let build_started = Instant::now();
    trace_latency_phase(
        "file_fact_cache",
        &format!(
            "start_review_scope_files_{}_production_{}",
            state.files.len(),
            production_files.len()
        ),
        Duration::ZERO,
    );
    let mut cached = if single_pass {
        state.build_index_single_pass(config)?
    } else {
        state.build_index(config)?
    };
    let consumed_sources = state.consumed.clone();
    let workspace_cache_key = state.cache_key();
    trace_latency_phase(
        "file_fact_cache",
        &cached.file_fact_cache.status_label(),
        build_started.elapsed(),
    );
    cancellation::checkpoint()?;
    rust_index::apply_oracle_policy(&mut cached.index, config.oracles());
    cancellation::checkpoint()?;
    #[cfg(test)]
    diff_scoped_preparation_probe::record();
    Ok(PreparedDiffScopedClassifiedWorkspace {
        consumed_sources,
        cached,
        workspace_cache_key,
        total_rust_files,
        total_production_files,
        production_files,
    })
}

pub(crate) fn evaluate_diff_scoped_classified_seams_from_prepared<'a>(
    prepared: &PreparedDiffScopedClassifiedWorkspace,
    input: PreparedDiffScopedEvaluationInput<'a>,
) -> Result<ScopedClassifiedSeamInventory, String> {
    let PreparedDiffScopedEvaluationInput {
        changed_files,
        changed_owner_names,
        absent_changed_files,
        with_repo_seam_limit,
        stages,
        consumer,
        cache_stats,
    } = input;
    // `prepare_diff_scoped_classified_workspace_from_state` already refused a
    // corpus change via `build_index`; repeating `verify_corpus_unchanged` on
    // every scope-local evaluation would reread the whole workspace (#3862).
    let production_files = &prepared.production_files;
    let cached = &prepared.cached;
    let production_file_set = production_files
        .iter()
        .map(|path| inventory_scope_key(path))
        .collect::<BTreeSet<_>>();
    let changed_file_set = changed_files
        .iter()
        .map(|path| inventory_scope_key(path))
        .filter(|path| production_file_set.contains(path))
        .collect::<BTreeSet<_>>();
    cancellation::checkpoint()?;
    let repo_seam_limit = with_repo_seam_limit
        .then(|| repo_seam_limit_from_index(production_files, &cached.index))
        .transpose()?;
    let caller_file_set = immediate_caller_file_set(
        &cached.index,
        &production_file_set,
        &changed_file_set,
        changed_owner_names,
    );
    let mut scoped_file_set = changed_file_set.clone();
    scoped_file_set.extend(caller_file_set.iter().cloned());
    let scoped_production_files = production_files
        .iter()
        .filter(|path| scoped_file_set.contains(&inventory_scope_key(path)))
        .cloned()
        .collect::<Vec<_>>();
    let (parser_declined_files, changed_production_files): (Vec<PathBuf>, Vec<PathBuf>) =
        production_files
            .iter()
            .filter(|path| changed_file_set.contains(&inventory_scope_key(path)))
            .cloned()
            .partition(|path| {
                cached
                    .index
                    .files()
                    .get(path)
                    .is_none_or(|facts| facts.used_lexical_fallback)
            });
    let immediate_caller_files = production_files
        .iter()
        .filter(|path| caller_file_set.contains(&inventory_scope_key(path)))
        .cloned()
        .collect::<Vec<_>>();
    cancellation::checkpoint()?;
    let seams_started = Instant::now();
    let (seams, shared_context) =
        inventory_seams_from_index_checked_with_context(&scoped_production_files, &cached.index)?;
    trace_latency_phase(
        "inventory_seams",
        "review_scope_ok",
        seams_started.elapsed(),
    );
    cancellation::checkpoint()?;
    let (classified, classified_seams_considered, unevaluated_seams, evidence_limitations) =
        if let Some((consumer, window_size)) = consumer {
            let (evaluated, unevaluated, limitations) =
                classify_scoped_seams_streamed_with_shared_context(
                    &seams,
                    &cached.index,
                    consumer,
                    window_size,
                    shared_context,
                )?;
            (Vec::new(), evaluated, unevaluated, limitations)
        } else {
            let (classified, unevaluated, limitations) = classify_scoped_seams_with_shared_context(
                seams,
                &cached.index,
                stages,
                shared_context,
            )?;
            let evaluated = classified.len();
            (classified, evaluated, unevaluated, limitations)
        };
    cancellation::checkpoint()?;
    let file_fact_cache = match cache_stats {
        DiffScopedCacheStatsAttribution::Preparation => prepared.cached.file_fact_cache.clone(),
        DiffScopedCacheStatsAttribution::Omit => FileFactCacheStats::zero_work(),
    };
    Ok(ScopedClassifiedSeamInventory {
        consumed_sources: prepared.consumed_sources.clone(),
        classified,
        classified_seams_considered,
        file_fact_cache,
        workspace_cache_key: prepared.workspace_cache_key.clone(),
        total_rust_files: prepared.total_rust_files,
        total_production_files: prepared.total_production_files,
        scoped_production_files,
        changed_production_files,
        parser_declined_files,
        immediate_caller_files,
        unevaluated_seams,
        absent_changed_files,
        repo_seam_limit,
        evidence_limitations,
    })
}

/// Shared body behind [`inventory_diff_scoped_classified_seams_at_with_config`].
/// The explicit `fast_path_enabled` flag is the removal control (issue
/// #3859, control 12): tests drive the disabled route directly instead
/// of mutating the process environment.
fn inventory_diff_scoped_classified_seams_inner<'a>(
    root: &Path,
    config: &RiprConfig,
    inputs: DiffScopeInputs<'a>,
    fast_path_enabled: bool,
    stages: Option<&'a DiffScopeEvidenceStages<'a>>,
    consumer: Option<(&'a mut dyn ScopedEvidenceConsumer, usize)>,
) -> Result<ScopedClassifiedSeamInventory, String> {
    let DiffScopeInputs {
        changed_files,
        changed_owner_names,
        generated_context,
        with_repo_seam_limit,
        complete_scope_reuse,
    } = inputs;
    cancellation::checkpoint()?;
    let absent_changed_files = workspace::changed_source_files_absent_from_worktree(
        root,
        changed_files.iter().map(PathBuf::as_path),
    );
    if fast_path_enabled {
        match try_no_impact_fast_path(root, config, changed_files, changed_owner_names) {
            Ok(NoImpactOutcome::Fast(inventory)) => {
                cancellation::checkpoint()?;
                let mut inventory = *inventory;
                inventory.absent_changed_files = absent_changed_files;
                return Ok(inventory);
            }
            Ok(NoImpactOutcome::Declined(reason)) => {
                trace_latency_phase(
                    "diff_scoped_inventory",
                    &format!("no_impact_fallback_{}", reason.as_str()),
                    Duration::ZERO,
                );
            }
            Err(error) => return Err(error),
        }
    } else {
        trace_latency_phase(
            "diff_scoped_inventory",
            "no_impact_fast_path_disabled",
            Duration::ZERO,
        );
    }
    // Complete-scope reuse never changes the staged/streamed consumers or
    // borrows their identity. Its callers ask for the canonical file scope,
    // whole or with one selected seam (#13884); a staged caller that carries
    // its own reuse identity never takes this route.
    let complete_scope_reuse = complete_scope_reuse.filter(|_| {
        stages.is_none_or(|stages| stages.reuse.is_none())
            && generated_context.is_none()
            && !with_repo_seam_limit
    });
    let reuse_candidate = stages
        .and_then(|stages| stages.reuse)
        .or(complete_scope_reuse);
    let reuse_requested = reuse_candidate.is_some() && consumer.is_none();
    let state = if reuse_requested {
        if let Some(paths) = generated_context {
            let (corpus, _) =
                discover_analyzable_rust_corpus_for_changed_paths(root, config, paths)?;
            collect_workspace_state_from_files(root, config, corpus.analyzable)?
        } else {
            collect_workspace_state(root, config)?
        }
    } else if let Some(paths) = generated_context {
        let (corpus, _) = discover_analyzable_rust_corpus_for_changed_paths(root, config, paths)?;
        workspace_state_from_paths(root, config, corpus.analyzable)
    } else {
        let rust_files = discover_analyzable_rust_corpus(root, config)?.analyzable;
        workspace_state_from_paths(root, config, rust_files)
    };
    cancellation::checkpoint()?;
    let (reuse_identity, workspace_cache_key) = if reuse_requested {
        let key = state.cache_key();
        // The shared key folds lossy text and rewrites `\\` to `/`. Complete
        // guidance names a file by native bytes, so it reuses only when this
        // corpus and root round-trip through that key exactly (#11358).
        let representable = complete_scope_reuse.is_none() || state.key_represents_paths_exactly();
        (
            reuse_candidate.filter(|_| consumer.is_none() && key.is_reusable() && representable),
            Some(key),
        )
    } else {
        (None, None)
    };
    if let (Some(identity), Some(key)) = (reuse_identity, workspace_cache_key.as_ref())
        && let Some(mut reused) = bound_inventory_reuse::lookup(key, identity)
    {
        trace_latency_phase(
            "diff_scoped_inventory",
            "staged_result_reused",
            Duration::ZERO,
        );
        reused.absent_changed_files = absent_changed_files;
        if complete_scope_reuse.is_some() {
            // Like a persisted hit, this invocation did no file-fact work. The
            // persisted entry's own disk read sits outside these file-fact stats.
            reused.file_fact_cache = FileFactCacheStats::default();
        }
        // The entry is for the hashed corpus; confirm it is still those bytes.
        // The carrier is this invocation's own observation of that corpus.
        reused.consumed_sources = state.consumed.clone();
        state.verify_corpus_unchanged()?;
        cancellation::checkpoint()?;
        return Ok(reused);
    }
    // One cache handle per call, so the Git tracked-files probe of the cache
    // root runs at most once for the lookup and the store.
    let persisted_cache =
        reuse_identity.map(|_| crate::analysis::seam_cache::RepoScopedInventoryCache::at(root));
    if let (Some(identity), Some(key)) = (reuse_identity, workspace_cache_key.as_ref())
        && let Some(cache) = persisted_cache.as_ref()
        && let Some(mut persisted) = persisted_bound_inventory::lookup(cache, key, identity)
    {
        trace_latency_phase(
            "diff_scoped_inventory",
            "persisted_result_reused",
            Duration::ZERO,
        );
        persisted.absent_changed_files = absent_changed_files;
        // The disk entry is for the hashed corpus; confirm the corpus is
        // still those bytes before accepting it or seeding the process.
        // The carrier is this invocation's own observation of that corpus.
        persisted.consumed_sources = state.consumed.clone();
        state.verify_corpus_unchanged()?;
        cancellation::checkpoint()?;
        bound_inventory_reuse::store(key, identity, &persisted);
        return Ok(persisted);
    }
    let prepared =
        prepare_diff_scoped_classified_workspace_from_state(state, config, !reuse_requested)?;
    let inventory = evaluate_diff_scoped_classified_seams_from_prepared(
        &prepared,
        PreparedDiffScopedEvaluationInput {
            changed_files,
            changed_owner_names,
            absent_changed_files,
            with_repo_seam_limit,
            stages,
            consumer,
            cache_stats: DiffScopedCacheStatsAttribution::Preparation,
        },
    )?;
    if let Some(identity) = reuse_identity {
        bound_inventory_reuse::store(&inventory.workspace_cache_key, identity, &inventory);
        if let Some(cache) = persisted_cache.as_ref() {
            persisted_bound_inventory::store(
                cache,
                &inventory.workspace_cache_key,
                identity,
                &inventory,
            );
        }
    }
    Ok(inventory)
}

/// Test-only count of whole-workspace diff-scoped preparations on this thread
/// (#3862).
#[cfg(test)]
pub(crate) mod diff_scoped_preparation_probe {
    use std::cell::Cell;

    thread_local! {
        static PREPARATIONS: Cell<usize> = const { Cell::new(0) };
    }

    pub(super) fn record() {
        PREPARATIONS.with(|count| count.set(count.get() + 1));
    }

    pub(crate) fn observe<T>(work: impl FnOnce() -> T) -> (T, usize) {
        PREPARATIONS.with(|count| count.set(0));
        let result = work();
        (result, PREPARATIONS.with(Cell::get))
    }
}

/// Test-only count of seams handed to evidence evaluation on this thread, so
/// a test can prove how many seams a scoped inventory actually evaluated.
#[cfg(test)]
pub(crate) mod evaluation_probe {
    use std::cell::Cell;

    thread_local! {
        static EVALUATED: Cell<usize> = const { Cell::new(0) };
    }

    pub(crate) fn record(count: usize) {
        EVALUATED.with(|evaluated| evaluated.set(evaluated.get() + count));
    }

    pub(crate) fn reset() {
        EVALUATED.with(|evaluated| evaluated.set(0));
    }

    pub(crate) fn evaluated() -> usize {
        EVALUATED.with(Cell::get)
    }
}

/// The repo-wide seam-limit fact without evidence or classification: the
/// same bounded seam walk and `limit_info` rule the full classified inventory
/// applies (`inventory_classified_seams_from_state_with_config`), over the
/// already-built index. An invalid override is `Err`, as there.
fn repo_seam_limit_from_index(
    production_files: &[PathBuf],
    index: &RustIndex,
) -> Result<Result<Option<SeamLimitInfo>, String>, String> {
    let limit_and_source = match repo_exposure_seam_limit() {
        Ok(limit) => limit,
        Err(error) => return Ok(Err(error)),
    };
    let limit = limit_and_source.as_ref().map(|(limit, _)| *limit);
    let bounded = inventory_seams_from_index_bounded(production_files, index, limit)?;
    Ok(Ok(limit_and_source.and_then(|(limit, source)| {
        (bounded.total_unique > limit).then_some(SeamLimitInfo {
            analyzed: bounded.seams.len(),
            total: bounded.total_unique,
            source,
        })
    })))
}

/// Classify the scoped seams, first stage only when `stages` accepts it.
/// Returns the classified seams, how many scoped seams were skipped, and
/// the evidence pass's limitations, non-empty when it failed closed (#13340).
/// Each stage rejects cancellation before classifying the evidence it
/// built, as [`classify_complete_scoped_evidence`] does for the full scope.
#[cfg(test)]
fn classify_scoped_seams(
    seams: Vec<RepoSeam>,
    index: &RustIndex,
    stages: Option<&DiffScopeEvidenceStages<'_>>,
) -> Result<(Vec<ClassifiedSeam>, usize, Vec<AnalysisLimitation>), String> {
    classify_scoped_seams_with_shared_context(seams, index, stages, None)
}

fn classify_scoped_seams_with_shared_context<'index>(
    seams: Vec<RepoSeam>,
    index: &'index RustIndex,
    stages: Option<&DiffScopeEvidenceStages<'_>>,
    shared_context: Option<test_grip_evidence::CompactGripContext<'index>>,
) -> Result<(Vec<ClassifiedSeam>, usize, Vec<AnalysisLimitation>), String> {
    let evidence_started = Instant::now();
    let pass = test_grip_evidence::EvidencePass::with_shared_context(index, shared_context);
    let mut evidence = Vec::new();
    let mut evaluated = vec![false; seams.len()];
    if let Some(stages) = stages {
        let first = seams
            .iter()
            .enumerate()
            .filter(|(_, seam)| (stages.first)(seam))
            .map(|(position, seam)| {
                evaluated[position] = true;
                seam.clone()
            })
            .collect::<Vec<_>>();
        trace_latency_phase(
            "evidence_for_seams",
            &format!(
                "review_scope_first_stage_seams_{}_of_{}",
                first.len(),
                seams.len()
            ),
            Duration::ZERO,
        );
        #[cfg(test)]
        evaluation_probe::record(first.len());
        evidence = pass.evidence_for(&first);
        cancellation::checkpoint()?;
        let classified_first =
            classify_seams_retaining(&first, &evidence, super::witness::repo_adapter_input(true));
        if (stages.sufficient)(&classified_first) {
            trace_latency_phase(
                "evidence_for_seams",
                "review_scope_first_stage_sufficient",
                evidence_started.elapsed(),
            );
            return Ok((
                classified_first,
                seams.len() - first.len(),
                pass.limitations()?,
            ));
        }
    }
    let rest = seams
        .iter()
        .zip(&evaluated)
        .filter(|(_, evaluated)| !**evaluated)
        .map(|(seam, _)| seam.clone())
        .collect::<Vec<_>>();
    trace_latency_phase(
        "evidence_for_seams",
        &format!("review_scope_start_seams_{}", rest.len()),
        Duration::ZERO,
    );
    #[cfg(test)]
    evaluation_probe::record(rest.len());
    // Evidence is per seam and pairs by id, so first-stage evidence
    // joins the rest without changing any seam's classification or the
    // original seam order.
    evidence.extend(pass.evidence_for(&rest));
    trace_latency_phase(
        "evidence_for_seams",
        "review_scope_ok",
        evidence_started.elapsed(),
    );
    let evidence_limitations = pass.limitations()?;
    Ok((
        classify_complete_scoped_evidence(seams, evidence)?,
        0,
        evidence_limitations,
    ))
}

/// Non-fallible evidence construction can stop with a partial vector. This
/// admission boundary rejects cancellation before classifying that vector.
fn classify_complete_scoped_evidence(
    seams: Vec<RepoSeam>,
    evidence: Vec<test_grip_evidence::TestGripEvidence>,
) -> Result<Vec<ClassifiedSeam>, String> {
    cancellation::checkpoint()?;
    Ok(classify_seams_owned_retaining(
        seams,
        evidence,
        super::witness::repo_adapter_input(true),
    ))
}

fn classify_seams_retaining(
    seams: &[RepoSeam],
    evidence: &[test_grip_evidence::TestGripEvidence],
    input: super::witness::AdapterInput,
) -> Vec<ClassifiedSeam> {
    let classified = seam_classification::classify_seams(seams, evidence);
    super::witness::retain_classified_seams(&classified, input);
    classified
}

fn classify_seams_owned_retaining(
    seams: Vec<RepoSeam>,
    evidence: Vec<test_grip_evidence::TestGripEvidence>,
    input: super::witness::AdapterInput,
) -> Vec<ClassifiedSeam> {
    let classified = seam_classification::classify_seams_owned(seams, evidence);
    super::witness::retain_classified_seams(&classified, input);
    classified
}

fn immediate_caller_file_set(
    index: &RustIndex,
    production_file_set: &BTreeSet<Vec<u8>>,
    changed_file_set: &BTreeSet<Vec<u8>>,
    changed_owner_names: &[String],
) -> BTreeSet<Vec<u8>> {
    let owner_call_names = changed_owner_names
        .iter()
        .filter_map(|owner| owner.rsplit("::").next())
        .map(str::trim)
        .filter(|name| !name.is_empty())
        .map(str::to_string)
        .collect::<BTreeSet<_>>();
    if owner_call_names.is_empty() {
        return BTreeSet::new();
    }

    index
        .functions()
        .iter()
        .filter(|function| !function.source_role.is_evidence_role())
        .filter_map(|function| {
            let file = inventory_scope_key(&function.file);
            (production_file_set.contains(&file)
                && !changed_file_set.contains(&file)
                && function
                    .calls
                    .iter()
                    .any(|call| owner_call_names.contains(&call.name)))
            .then_some(file)
        })
        .collect()
}

fn normalized_inventory_path(path: &Path) -> String {
    path.to_string_lossy()
        .replace('\\', "/")
        .trim_start_matches("./")
        .to_string()
}

/// Lossless scope identity for inventory set membership (#6884): the same
/// slash normalization and `./` strip as [`normalized_inventory_path`],
/// computed on the path's exact bytes, so two names differing only in
/// invalid UTF-8 bytes (Unix) or lone surrogates (Windows) never merge.
/// Display and role consumers keep the lossy string; only set
/// construction and probing use this key.
fn inventory_scope_key(path: &Path) -> Vec<u8> {
    #[cfg(unix)]
    {
        use std::os::unix::ffi::OsStrExt;
        normalize_scope_key_bytes(path.as_os_str().as_bytes())
    }
    #[cfg(not(unix))]
    {
        use std::os::windows::ffi::OsStrExt;
        // Wide units round-trip WTF-8 losslessly; flatten little-endian
        // so the key stays a plain byte string on every platform.
        let units: Vec<u16> = path
            .as_os_str()
            .encode_wide()
            .map(|unit| {
                if unit == u16::from(b'\\') {
                    u16::from(b'/')
                } else {
                    unit
                }
            })
            .collect();
        let mut stripped = &units[..];
        while let Some(rest) = stripped.strip_prefix(&[u16::from(b'.'), u16::from(b'/')]) {
            stripped = rest;
        }
        stripped
            .iter()
            .flat_map(|unit| unit.to_le_bytes())
            .collect()
    }
}

#[cfg(unix)]
fn normalize_scope_key_bytes(bytes: &[u8]) -> Vec<u8> {
    let mut key: Vec<u8> = bytes
        .iter()
        .map(|byte| if *byte == b'\\' { b'/' } else { *byte })
        .collect();
    // Repeatedly, like `trim_start_matches`: `././x` keys as `x`.
    let mut start = 0;
    while key.get(start..).is_some_and(|rest| rest.starts_with(b"./")) {
        start += 2;
    }
    if start > 0 {
        key.drain(..start);
    }
    key
}

/// Return the effective seam limit and its source.
///
/// - Env var unset → `Some((DEFAULT_REPO_EXPOSURE_SEAM_LIMIT, Default))` — always-on cap.
/// - Env var = "0" → `None` — operator opt-out: unbounded.
/// - Env var = N > 0 → `Some((N, Configured))`.
/// - Anything else → `Err` naming the variable (#4529). Only an explicit `0`
///   removes the cap, so a typo never turns the memory guard off.
pub(crate) fn repo_exposure_seam_limit() -> Result<Option<(usize, SeamLimitSource)>, String> {
    let pilot_default = PILOT_INVENTORY_DEFAULT.load(Ordering::Relaxed);
    seam_limit_from_env(
        REPO_EXPOSURE_SEAM_LIMIT_ENV,
        if pilot_default == 0 {
            DEFAULT_REPO_EXPOSURE_SEAM_LIMIT
        } else {
            pilot_default
        },
        std::env::var(REPO_EXPOSURE_SEAM_LIMIT_ENV),
    )
}

/// Shared parser for the seam caps whose `0` means "unbounded"
/// (`RIPR_REPO_EXPOSURE_SEAM_LIMIT`, `RIPR_PILOT_SEAM_BUDGET`). Fails closed
/// like `positive_limit_from_env`: an unparseable value is an error, never
/// the opt-out.
fn seam_limit_from_env(
    env_name: &str,
    default: usize,
    value: Result<String, std::env::VarError>,
) -> Result<Option<(usize, SeamLimitSource)>, String> {
    match value {
        Ok(raw) => parse_seam_limit(env_name, &raw)
            .map(|limit| limit.map(|n| (n, SeamLimitSource::Configured))),
        Err(std::env::VarError::NotPresent) => Ok(Some((default, SeamLimitSource::Default))),
        Err(std::env::VarError::NotUnicode(value)) => Err(format!(
            "{env_name} is not valid UTF-8 (got {value:?}): set a positive seam count, or 0 to \
             remove the cap"
        )),
    }
}

fn parse_seam_limit(env_name: &str, value: &str) -> Result<Option<usize>, String> {
    let trimmed = value.trim();
    let invalid = |value: &str| {
        format!(
            "{env_name} `{value}` is not a seam count: set a positive integer, or 0 to remove \
             the cap"
        )
    };
    match trimmed.parse::<usize>() {
        // Only the exact spelling `0` is the opt-out: `+0` and `00` also parse
        // as zero, but the documented opt-out form is `0` (#4606 review).
        Ok(0) if trimmed == "0" => Ok(None),
        Ok(0) => Err(invalid(value)),
        Ok(limit) => Ok(Some(limit)),
        Err(_) => Err(invalid(value)),
    }
}

/// Legacy truncate-after-materialization helper (issue #4997): production
/// now bounds during construction, so this survives only as the oracle the
/// truncation-format unit tests pin.
#[cfg(test)]
fn apply_repo_exposure_seam_limit_inner(
    seams: &mut Vec<RepoSeam>,
    limit: usize,
    source: SeamLimitSource,
) -> Option<SeamLimitInfo> {
    let total = seams.len();
    if total <= limit {
        return None;
    }
    seams.truncate(limit);
    trace_latency_phase(
        "repo_exposure_seam_limit",
        &format!("limit_{}_of_{total}", seams.len()),
        Duration::ZERO,
    );
    Some(SeamLimitInfo {
        analyzed: seams.len(),
        total,
        source,
    })
}

#[cfg(test)]
fn apply_repo_exposure_seam_limit_for_test(
    seams: &mut Vec<RepoSeam>,
    limit_and_source: Option<(usize, SeamLimitSource)>,
) -> Option<SeamLimitInfo> {
    let (limit, source) = limit_and_source?;
    apply_repo_exposure_seam_limit_inner(seams, limit, source)
}

/// Apply the pilot seam budget to an already-classified slice, returning
/// a `SeamLimitInfo` when the slice was truncated, or `None` when the full
/// slice fits within the budget.
///
/// The budget is resolved in priority order:
/// 1. `RIPR_PILOT_SEAM_BUDGET=0` → unbounded (operator opt-out).
/// 2. `RIPR_PILOT_SEAM_BUDGET=N` (N > 0) → configured cap N.
/// 3. Env var unset → `DEFAULT_PILOT_SEAM_BUDGET` (always-on default).
///
/// Seams for which `keep` returns true (pilot passes "on a line of the
/// current change") survive the cut ahead of the inventory-order prefix, so
/// a changed seam past the budget can still be ranked change-first. The
/// retained set keeps inventory order and the budget's size.
pub(crate) fn apply_pilot_seam_budget(
    classified: &mut Vec<super::seam_classification::ClassifiedSeam>,
    keep: impl Fn(&super::seam_classification::ClassifiedSeam) -> bool,
) -> Result<Option<SeamLimitInfo>, String> {
    Ok(pilot_seam_budget()?
        .and_then(|(limit, source)| apply_pilot_seam_budget_inner(classified, limit, source, keep)))
}

pub(crate) fn apply_pilot_seam_budget_inner(
    classified: &mut Vec<super::seam_classification::ClassifiedSeam>,
    limit: usize,
    source: SeamLimitSource,
    keep: impl Fn(&super::seam_classification::ClassifiedSeam) -> bool,
) -> Option<SeamLimitInfo> {
    let total = classified.len();
    if total <= limit {
        return None;
    }
    let kept: Vec<bool> = classified.iter().map(&keep).collect();
    let mut slots = limit.saturating_sub(kept.iter().filter(|kept| **kept).count());
    let mut index = 0;
    classified.retain(|_| {
        let retain = kept[index]
            || (slots > 0 && {
                slots -= 1;
                true
            });
        index += 1;
        retain
    });
    classified.truncate(limit);
    Some(SeamLimitInfo {
        analyzed: classified.len(),
        total,
        source,
    })
}

/// Return the effective pilot seam budget and its source.
///
/// - Env var unset → `Some((DEFAULT_PILOT_SEAM_BUDGET, Default))`.
/// - Env var = `"0"` → `None` (operator opt-out: unbounded).
/// - Env var = N > 0 → `Some((N, Configured))`.
/// - Anything else → `Err` naming the variable (#4529).
pub(crate) fn pilot_seam_budget() -> Result<Option<(usize, SeamLimitSource)>, String> {
    seam_limit_from_env(
        PILOT_SEAM_BUDGET_ENV,
        DEFAULT_PILOT_SEAM_BUDGET,
        std::env::var(PILOT_SEAM_BUDGET_ENV),
    )
}

/// Environment variable that overrides how many packets the pilot
/// `agent-seam-packets.json` artifact carries. `0` writes every packet.
pub(crate) const PILOT_PACKET_BUDGET_ENV: &str = "RIPR_PILOT_PACKET_BUDGET";

/// Default number of packets in the pilot `agent-seam-packets.json`. Each
/// packet is several KB, and a repo-scope run can hold hundreds of
/// `inspect_static_limitation` packets (2-4 MB in total), which is more than
/// an agent can read. The bound keeps the file readable; the full packet set
/// stays one `ripr check --format agent-seam-packets-json` or one
/// `RIPR_PILOT_PACKET_BUDGET=0` rerun away.
pub(crate) const DEFAULT_PILOT_PACKET_BUDGET: usize = 3;

/// Resolve the pilot packet bound.
///
/// - Env var unset: `Some((DEFAULT_PILOT_PACKET_BUDGET, Default))`.
/// - `"0"`: `None` (operator opt-out: every packet).
/// - N > 0: `Some((N, Configured))`.
/// - Anything else: `Err` naming the variable.
pub(crate) fn pilot_packet_budget() -> Result<Option<(usize, SeamLimitSource)>, String> {
    seam_limit_from_env(
        PILOT_PACKET_BUDGET_ENV,
        DEFAULT_PILOT_PACKET_BUDGET,
        std::env::var(PILOT_PACKET_BUDGET_ENV),
    )
}

#[cfg(test)]
fn inventory_seam_grip_class_counts_from_state_with_config(
    state: &OwnedWorkspaceState,
    mut cached: super::facts::CachedRustIndex,
    config: &RiprConfig,
) -> Result<SeamGripClassCounts, String> {
    let production_files = production_files_from_state_with_role(state, config);
    trace_latency_phase(
        "file_fact_cache",
        &format!(
            "start_files_{}_production_{}",
            state.files.len(),
            production_files.len()
        ),
        Duration::ZERO,
    );
    trace_latency_phase(
        "file_fact_cache",
        &cached.file_fact_cache.status_label(),
        Duration::ZERO,
    );
    rust_index::apply_oracle_policy(&mut cached.index, config.oracles());
    let seams = inventory_seams_from_index_checked(&production_files, &cached.index)?;
    let mut counts = SeamGripClassCounts::new(seams.len());
    let context = test_grip_evidence::CompactGripContext::new(&cached.index);
    for seam in &seams {
        let evidence = test_grip_evidence::compact_evidence_for_seam(seam, &context);
        cancellation::checkpoint()?;
        let class = seam_classification::classify_seam(seam, &evidence);
        counts.increment(class);
    }
    Ok(counts)
}

/// Exact registered test-harness target identities (#3532), normalized to
/// the forward-slashed workspace-relative form the role context compares.
/// Validated against parsed Cargo target metadata (#3608): only
/// registrations whose owning manifest declares the target
/// `harness = false` keep the file-wide evidence-role grant.
fn harness_targets_from_config(
    root: &Path,
    config: &RiprConfig,
) -> std::collections::BTreeSet<PathBuf> {
    rust_index::validated_file_wide_harness_targets(root, harness_registrations(config))
}

/// Registration list for the harness-aware index builds (#3532). Empty
/// without registrations; the index build is then a no-op for the
/// registry and every output stays byte-identical.
fn harness_registrations(config: &RiprConfig) -> &[crate::config::TestHarnessRegistration] {
    config.analysis().test_harnesses()
}

fn production_files_from_state_with_role(
    state: &OwnedWorkspaceState,
    config: &RiprConfig,
) -> Vec<PathBuf> {
    production_files_with_role(&state.workspace_root, config, &state.files)
}

fn production_files_with_role(root: &Path, config: &RiprConfig, files: &[PathBuf]) -> Vec<PathBuf> {
    let context = production_role_context(root, config, files.iter().map(PathBuf::as_path));
    files
        .iter()
        .filter(|path| workspace::seeds_repo_seams(path, &context))
        .cloned()
        .collect()
}

/// Producer-owned source role (#3283): layout plus declared Cargo
/// targets plus the repository production-like opt-in. Shared by the
/// full inventory path and the warm no-impact fast path (issue #3859)
/// so both derive the identical production set; the fast path feeds it
/// discovered paths instead of read file contents, which is exact
/// because role classification never consults file bytes.
fn production_role_context<'a, I>(
    workspace_root: &Path,
    config: &RiprConfig,
    files: I,
) -> workspace::SourceRoleContext
where
    I: IntoIterator<Item = &'a Path>,
{
    let mut context = workspace::context_for_files(workspace_root, files);
    context.production_like_targets = config.analysis().production_like_targets().clone();
    context.harness_targets = harness_targets_from_config(workspace_root, config);
    context
}

/// Collect the per-file content + intent + suppressions inputs the
/// cache key derives from. Key-only callers (workspace identity, the
/// diff-scoped reuse lookup) still need this hashing read on its own.
/// The repo-exposure paths fold the same hash into the single-pass
/// index build (`OwnedWorkspaceState::build_index_single_pass`,
/// #8643) only once a fingerprint-derived key has already proved the
/// classified cache misses; with no such key they collect here first
/// so a warm cache hit never pays for an index build.
///
/// Hashes the **same analyzable Rust file set fed to `build_index`** —
/// production seam sources *and* test evidence sources, after the generated
/// skip `ripr check` uses. `ClassifiedSeam` carries `TestGripEvidence`
/// derived from test files, so a test-only edit must invalidate the cache;
/// filtering to production-only here would let stale grip evidence survive a
/// test rewrite. Generated files are excluded from this hash so an edit there
/// does not bust the inventory cache.
fn collect_workspace_state(
    root: &Path,
    config: &RiprConfig,
) -> Result<OwnedWorkspaceState, String> {
    let rust_files = discover_analyzable_rust_corpus(root, config)?.analyzable;
    collect_workspace_state_from_files(root, config, rust_files)
}

/// Collect the workspace state for a pre-discovered corpus file list.
/// Callers that already ran discovery for the corpus fingerprint scan
/// (issue #2108) pass the list through so the directory walk is not
/// repeated.
///
/// Streaming form (issue #4996): each file is read once to fold its
/// content identity into the aggregate corpus hash, then its bytes are
/// released immediately. The state retains sorted paths plus the final
/// `files_content_hash` — never the raw corpus — so peak live source
/// bytes stay bounded by the largest single file while the hash remains
/// byte-identical to [`super::seam_cache::files_content_hash`].
fn collect_workspace_state_from_files(
    root: &Path,
    config: &RiprConfig,
    rust_files: Vec<PathBuf>,
) -> Result<OwnedWorkspaceState, String> {
    let mut sorted_files = rust_files;
    sorted_files.sort();
    let mut builder = FilesContentHashBuilder::new();
    let mut consumed = super::consumed_source::ConsumedRustSources::default();
    for path in &sorted_files {
        cancellation::checkpoint()?;
        let bytes = std::fs::read(root.join(path))
            .map_err(|err| format!("read {} failed: {err}", path.display()))?;
        builder.push(path, &bytes);
        #[cfg(test)]
        hash_pass_source_reads::record_file_read();
        // #7357: the raw buffer is observed here, before any parse or cache
        // lookup; the later index read is refused unless it hashes the same.
        consumed.record(path, Some(&bytes));
        // `bytes` drops here, before the next file is read.
    }
    #[cfg(test)]
    between_passes::run(root);
    Ok(OwnedWorkspaceState {
        consumed,
        workspace_root: root.to_path_buf(),
        files: sorted_files,
        files_content_hash: builder.finish(),
        config_text: Some(classified_config_identity(config)),
        test_intent_text: read_optional(root, &Path::new(".ripr").join("test_intent.toml")),
        suppressions_text: read_optional(root, config.suppressions().path()),
    })
}

/// Path and key-context state without a hashing read (#6758). The content
/// hash and consumed-source observations are filled by
/// [`OwnedWorkspaceState::build_index_single_pass`].
fn workspace_state_from_paths(
    root: &Path,
    config: &RiprConfig,
    rust_files: Vec<PathBuf>,
) -> OwnedWorkspaceState {
    let mut sorted_files = rust_files;
    sorted_files.sort();
    OwnedWorkspaceState {
        consumed: super::consumed_source::ConsumedRustSources::default(),
        workspace_root: root.to_path_buf(),
        files: sorted_files,
        files_content_hash: String::new(),
        config_text: Some(classified_config_identity(config)),
        test_intent_text: read_optional(root, &Path::new(".ripr").join("test_intent.toml")),
        suppressions_text: read_optional(root, config.suppressions().path()),
    }
}

/// Test-only counter for corpus content reads in
/// [`collect_workspace_state_from_files`] (#6758).
#[cfg(test)]
pub(in crate::analysis) mod hash_pass_source_reads {
    use std::cell::Cell;

    thread_local! {
        static READS: Cell<usize> = const { Cell::new(0) };
    }

    pub(in crate::analysis) fn record_file_read() {
        READS.with(|reads| reads.set(reads.get().saturating_add(1)));
    }

    pub(in crate::analysis) fn observe<T>(work: impl FnOnce() -> T) -> (T, usize) {
        READS.with(|reads| reads.set(0));
        let result = work();
        (result, READS.with(Cell::get))
    }
}

/// Discover the analyzable corpus and compute its stat-only fingerprint
/// in one pass (issue #2108, #4788). Generated Rust that `ripr check`
/// skips is excluded from both the file set and the fingerprint so the
/// exclusion policy is part of cache identity. The fingerprint is `None`
/// when any file cannot be stat'd, and on any platform where
/// [`corpus_fingerprint`] refuses to sign because no field of the stat
/// tuple is a content-change witness (issue #3848); callers then fall
/// back to the always-correct content read.
fn scan_corpus_fingerprint(
    root: &Path,
    config: &RiprConfig,
) -> Result<AnalyzableRustCorpus, String> {
    discover_analyzable_rust_corpus(root, config)
}

/// Bind classified reuse to the same effective producer-consumed configuration
/// as repo-exposure artifacts. Retain raw text as an additional conservative
/// invalidator; public typed overrides need not update that provenance text.
fn classified_config_identity(config: &RiprConfig) -> String {
    format!(
        "{}\0{}",
        crate::config::repo_exposure_config_identity_hash(config),
        config.source_text().unwrap_or("")
    )
}

/// Cache-key inputs other than the corpus content hash, in owned form so
/// the fingerprint fast path can build a key without holding file bytes.
struct WorkspaceKeyInputs {
    cfg_features: Option<String>,
    config_text: Option<String>,
    test_intent_text: Option<String>,
    suppressions_text: Option<String>,
}

fn workspace_key_inputs(root: &Path, config: &RiprConfig) -> WorkspaceKeyInputs {
    WorkspaceKeyInputs {
        cfg_features: std::env::var("RIPR_CFG_FEATURES").ok(),
        config_text: Some(classified_config_identity(config)),
        test_intent_text: read_optional(root, &Path::new(".ripr").join("test_intent.toml")),
        suppressions_text: read_optional(root, config.suppressions().path()),
    }
}

/// Read-only selection for current-input export. Use the ordinary corpus and
/// key authorities, but never update the live fingerprint cache during export.
pub(crate) fn current_cache_keys_at(
    root: &Path,
    config: &RiprConfig,
) -> Result<
    (
        RepoSeamCacheKey,
        Vec<super::seam_cache::RepoFileFactCacheKey>,
    ),
    String,
> {
    repo_exposure_seam_limit()?;
    let mut files = discover_analyzable_rust_corpus(root, config)?.analyzable;
    files.sort();
    let inputs = workspace_key_inputs(root, config);
    let mut builder = FilesContentHashBuilder::new();
    let mut keys = Vec::with_capacity(files.len());
    for path in files {
        cancellation::checkpoint()?;
        let bytes = std::fs::read(root.join(&path))
            .map_err(|error| format!("read {} for cache export: {error}", path.display()))?;
        let key = super::seam_cache::RepoFileFactCacheKey::new(&path, &bytes);
        builder.push_digest(&path, key.content_hash());
        keys.push(key);
    }
    let key = inputs.cache_key(root, builder.finish());
    key.require_reusable()?;
    Ok((key, keys))
}

impl WorkspaceKeyInputs {
    fn cache_key(&self, root: &Path, files_content_hash: String) -> RepoSeamCacheKey {
        WorkspaceKeyContext {
            workspace_root: root,
            cfg_features: self.cfg_features.as_deref(),
            config_text: self.config_text.as_deref(),
            test_intent_text: self.test_intent_text.as_deref(),
            suppressions_text: self.suppressions_text.as_deref(),
        }
        .cache_key(files_content_hash)
    }
}

/// Resolve the workspace cache key from the corpus fingerprint store
/// (issue #2108). Returns `Some(key)` only when the store holds a mapping
/// for the corpus's current stat-only signature; that key is byte-identical
/// to the key a full content read would compute, so a cache hit through it
/// is exactly as authoritative as one through the read-everything path.
fn fingerprint_cached_workspace_key(
    root: &Path,
    inputs: &WorkspaceKeyInputs,
    fingerprint: Option<&str>,
) -> Option<RepoSeamCacheKey> {
    let stored_hash = RepoCorpusFingerprintCache::at(root).lookup(root, fingerprint?)?;
    Some(inputs.cache_key(root, stored_hash))
}

/// Persist `fingerprint -> files_content_hash` after a full content read
/// (issue #2108). The mapping is stored only when the corpus signature is
/// identical before and after the read, so a fingerprint can never be
/// paired with a hash derived from a corpus with a *different* signature.
/// Best-effort: a store failure degrades the next run to the old
/// read-everything path and is logged, never fatal.
fn store_corpus_fingerprint_mapping(
    state: &OwnedWorkspaceState,
    pre_read_fingerprint: Option<String>,
    key: &RepoSeamCacheKey,
    store_failures: &mut FileFactCacheStats,
) {
    let Some(fingerprint) = pre_read_fingerprint else {
        return;
    };
    let post_read = corpus_fingerprint(&state.workspace_root, &state.files);
    if post_read.as_deref() != Some(fingerprint.as_str()) {
        // The corpus changed while it was being read; the signature no
        // longer describes the hashed bytes, so storing would be dishonest.
        return;
    }
    if let Err(reason) = RepoCorpusFingerprintCache::at(&state.workspace_root).store(
        &state.workspace_root,
        &fingerprint,
        &key.files_content_hash,
    ) {
        eprintln!("ripr: corpus fingerprint cache store ignored ({reason})");
        store_failures.record_store_failure(
            PathBuf::from(CORPUS_FINGERPRINT_STORE_FAILURE_PATH),
            FileFactStoreError {
                stage: FileFactStoreStage::CorpusFingerprintStore,
                message: reason,
            },
        );
    }
}

/// Identity input only (hashed, never echoed). Read through the same
/// root-contained, regular-file, size-capped reader as the suppressions
/// loader, so a checkout's link out of the repository, FIFO or `/dev/zero`
/// at a config path neither feeds outside bytes into the identity nor blocks
/// or exhausts the workspace scan (#15546).
fn read_optional(root: &Path, relative_path: &Path) -> Option<String> {
    crate::bounded_input::read_root_metadata_toml(root, relative_path, "workspace config")
        .ok()
        .flatten()
}

/// Whether the aggregate key's `\` to `/` fold is lossless for `text` when the
/// platform separator is `separator`. Split out so the Windows rule is testable
/// on every host.
fn paths_fold_losslessly_in_key(text: &str, separator: char) -> bool {
    separator == '\\' || !text.contains('\\')
}

/// Owned workspace state for the inventory pipeline (issue #4996).
///
/// Holds sorted corpus paths plus the aggregate `files_content_hash` —
/// never the raw source bytes. The hash is folded incrementally at
/// collect time and stays byte-identical to
/// [`super::seam_cache::files_content_hash`], so cache keys keep their
/// exact meaning while peak live source bytes stay bounded. The
/// `files: Vec<PathBuf>` type (no `Vec<u8>` anywhere) is the
/// compile-time bound: reintroducing a retained corpus breaks the
/// `workspace_state_holds_no_source_bytes` test build.
struct OwnedWorkspaceState {
    /// Per-path digests of the raw bytes the hashing pass read (#7357).
    consumed: super::consumed_source::ConsumedRustSources,
    workspace_root: PathBuf,
    files: Vec<PathBuf>,
    files_content_hash: String,
    config_text: Option<String>,
    test_intent_text: Option<String>,
    suppressions_text: Option<String>,
}

/// Test-only hook between the hashing read in
/// [`collect_workspace_state_from_files`] and the streaming index read, so
/// a test can change the workspace exactly where a concurrent edit would.
#[cfg(test)]
mod between_passes {
    use std::cell::RefCell;
    use std::path::{Path, PathBuf};

    type Hook = (PathBuf, Box<dyn FnMut()>);
    thread_local! {
        static HOOK: RefCell<Option<Hook>> = const { RefCell::new(None) };
    }

    /// Run `hook` once after the next hashing read of `root` on this thread.
    pub(super) fn install(root: &Path, hook: impl FnMut() + 'static) {
        HOOK.with(|slot| *slot.borrow_mut() = Some((root.into(), Box::new(hook))));
    }

    pub(super) fn run(root: &Path) {
        let hook = HOOK.with(|slot| {
            let mut slot = slot.borrow_mut();
            if slot.as_ref().is_some_and(|(path, _)| path == root) {
                slot.take()
            } else {
                None
            }
        });
        if let Some((_, mut hook)) = hook {
            hook();
        }
    }
}

/// Test-only raw-source lifetime instrument (#5132). Streamed file-fact
/// batches charge the bytes they hold until they drop, so the review path
/// can prove no raw source is live at evidence construction.
#[cfg(test)]
pub(in crate::analysis) mod source_lifetime_probe {
    use std::{
        cell::RefCell,
        path::{Path, PathBuf},
        sync::{Arc, Mutex},
    };

    #[derive(Clone, Default)]
    pub(super) struct Counts {
        pub(super) constructed: usize,
        pub(super) destroyed: usize,
        pub(super) source_bytes: usize,
        pub(super) live_bytes: usize,
        pub(super) evidence_boundaries: Vec<usize>,
    }
    type Observer = (PathBuf, Arc<Mutex<Counts>>);
    thread_local! {
        static OBSERVER: RefCell<Option<Observer>> = const { RefCell::new(None) };
    }
    pub(super) struct Guard(Option<Observer>);
    impl Guard {
        pub(super) fn install(root: &Path) -> (Self, Arc<Mutex<Counts>>) {
            let counts = Arc::new(Mutex::new(Counts::default()));
            let previous = OBSERVER.with(|slot| slot.replace(Some((root.into(), counts.clone()))));
            (Self(previous), counts)
        }
    }
    impl Drop for Guard {
        fn drop(&mut self) {
            OBSERVER.with(|slot| {
                let _ = slot.replace(self.0.take());
            });
        }
    }
    pub(in crate::analysis) struct Lease(Option<(Arc<Mutex<Counts>>, usize)>);
    pub(in crate::analysis) fn constructed(root: &Path, bytes: usize) -> Lease {
        OBSERVER.with(|slot| {
            let slot = slot.borrow();
            let Some((_, counts)) = slot.as_ref().filter(|(path, _)| path == root) else {
                return Lease(None);
            };
            let mut state = counts
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            state.constructed += 1;
            state.source_bytes += bytes;
            state.live_bytes += bytes;
            Lease(Some((counts.clone(), bytes)))
        })
    }
    impl Drop for Lease {
        fn drop(&mut self) {
            if let Some((counts, bytes)) = &self.0 {
                let mut state = counts
                    .lock()
                    .unwrap_or_else(std::sync::PoisonError::into_inner);
                state.destroyed += 1;
                assert!(state.live_bytes >= *bytes, "source lease underflow");
                state.live_bytes -= bytes;
            }
        }
    }
    pub(super) fn observe_evidence_boundary() {
        OBSERVER.with(|slot| {
            if let Some((_, counts)) = &*slot.borrow() {
                let mut state = counts
                    .lock()
                    .unwrap_or_else(std::sync::PoisonError::into_inner);
                let live = state.live_bytes;
                state.evidence_boundaries.push(live);
            }
        });
    }
}

impl OwnedWorkspaceState {
    /// Build the file-fact index for this state's corpus. The build reads
    /// each file again, so it is refused when those bytes are not the ones
    /// this state hashed: the caller's cache key would otherwise name
    /// facts from a different workspace (#4996). Nothing is stored or
    /// returned as complete from a refused build.
    fn build_index(&self, config: &RiprConfig) -> Result<super::facts::CachedRustIndex, String> {
        // The fold is in input order, and `files_content_hash` folds sorted
        // paths, so the two compare only for sorted input.
        debug_assert!(self.files.windows(2).all(|pair| pair[0] <= pair[1]));
        let cached = rust_index::build_index_from_paths_with_cache_and_test_harnesses(
            &self.workspace_root,
            &self.files,
            harness_registrations(config),
        )?;
        if cached.files_content_hash != self.files_content_hash {
            return Err(format!(
                "workspace Rust sources under {} changed during analysis; retry the run",
                self.workspace_root.display()
            ));
        }
        Ok(cached)
    }

    /// Build the file-fact index in one streaming read pass (#6758). The
    /// aggregate hash, cache key inputs and consumed-source carrier all come
    /// from this pass; there is no separate hashing read.
    fn build_index_single_pass(
        &mut self,
        config: &RiprConfig,
    ) -> Result<super::facts::CachedRustIndex, String> {
        debug_assert!(self.files_content_hash.is_empty());
        debug_assert!(self.files.windows(2).all(|pair| pair[0] <= pair[1]));
        let cached = rust_index::build_index_from_paths_with_cache_and_test_harnesses_and_consumed(
            &self.workspace_root,
            &self.files,
            harness_registrations(config),
            Some(&mut self.consumed),
        )?;
        self.files_content_hash = cached.files_content_hash.clone();
        Ok(cached)
    }

    /// Re-read the corpus and require the bytes this state hashed (#9899).
    /// `build_index` makes this second-read check on the computing path; a
    /// persisted result is served without building an index, so it makes the
    /// same check here, over the same file set and hash, before it is
    /// accepted. A moved source is refused exactly as on the cold path.
    fn verify_corpus_unchanged(&self) -> Result<(), String> {
        let mut builder = FilesContentHashBuilder::new();
        for path in &self.files {
            cancellation::checkpoint()?;
            let bytes = std::fs::read(self.workspace_root.join(path))
                .map_err(|err| format!("read {} failed: {err}", path.display()))?;
            builder.push(path, &bytes);
        }
        if builder.finish() == self.files_content_hash {
            Ok(())
        } else {
            Err(format!(
                "workspace Rust sources under {} changed during analysis; retry the run",
                self.workspace_root.display()
            ))
        }
    }

    /// Whether the aggregate key distinguishes every corpus path and the root
    /// by their exact spelling. It folds `to_string_lossy` text and maps `\\`
    /// to `/`, so a non-UTF-8 name or a literal backslash can collide with a
    /// different path (for example `tests\\a.rs` against `tests/a.rs`).
    ///
    /// Where `\` is the platform separator (native Windows) it is the same
    /// separator the key folds to `/`, so it loses nothing and stays reusable;
    /// elsewhere it is an ordinary file-name byte and is unrepresentable.
    fn key_represents_paths_exactly(&self) -> bool {
        self.workspace_root.to_str().is_some()
            && self.files.iter().all(|path| {
                path.to_str().is_some_and(|text| {
                    paths_fold_losslessly_in_key(text, std::path::MAIN_SEPARATOR)
                })
            })
    }

    fn cache_key(&self) -> super::seam_cache::RepoSeamCacheKey {
        let cfg_features = std::env::var("RIPR_CFG_FEATURES").ok();
        WorkspaceKeyContext {
            workspace_root: &self.workspace_root,
            cfg_features: cfg_features.as_deref(),
            config_text: self.config_text.as_deref(),
            test_intent_text: self.test_intent_text.as_deref(),
            suppressions_text: self.suppressions_text.as_deref(),
        }
        .cache_key(self.files_content_hash.clone())
    }
}

/// Inventory seams from a pre-built index. Public(crate) so tests can
/// drive the walker without re-running file discovery.
pub(crate) fn inventory_seams_from_index_checked(
    production_files: &[PathBuf],
    index: &RustIndex,
) -> Result<Vec<RepoSeam>, String> {
    Ok(inventory_seams_from_index_checked_with_context(production_files, index)?.0)
}

/// [`inventory_seams_from_index_checked`] plus the field admission's grip
/// context when admission built one, so the caller's evidence pass reuses it
/// instead of building a second context for the same index (Wave F2a).
pub(crate) fn inventory_seams_from_index_checked_with_context<'index>(
    production_files: &[PathBuf],
    index: &'index RustIndex,
) -> Result<
    (
        Vec<RepoSeam>,
        Option<test_grip_evidence::CompactGripContext<'index>>,
    ),
    String,
> {
    if let Some(disclosure) = rust_index::lexical_fallback_disclosure(index) {
        eprintln!("{disclosure}");
    }
    rust_index::eprint_index_limit_disclosures(index);
    seams_from_index_files_with_context(production_files, index)
}

/// [`inventory_seams_from_index_checked`] for tests, which are never
/// cancelled.
#[cfg(test)]
pub(crate) fn inventory_seams_from_index(
    production_files: &[PathBuf],
    index: &RustIndex,
) -> Vec<RepoSeam> {
    inventory_seams_from_index_checked(production_files, index).unwrap_or_default()
}

/// One bounded seam index over a caller-named file set (#8547), built
/// once through the file-fact cache and shared by the consumers that
/// would otherwise each rebuild it (the `ripr check` stub and repair
/// routes, and the stub resolver's repeated consumer probes). Seam
/// shapes and classification read the same post-processed facts the
/// per-consumer builders produced; only the build is shared, and it is
/// scoped to one invocation: nothing is retained across runs.
pub(crate) struct FileSeamIndex {
    index: RustIndex,
    files: std::collections::BTreeSet<PathBuf>,
}

impl FileSeamIndex {
    pub(crate) fn build(
        root: &Path,
        config: &RiprConfig,
        files: &[PathBuf],
    ) -> Result<Self, String> {
        let cached = rust_index::build_index_from_paths_with_cache_and_test_harnesses(
            root,
            files,
            harness_registrations(config),
        )?;
        let mut index = cached.index;
        rust_index::apply_oracle_policy(&mut index, config.oracles());
        Ok(Self {
            index,
            files: files.iter().cloned().collect(),
        })
    }

    pub(crate) fn covers(&self, files: &[PathBuf]) -> bool {
        files.iter().all(|file| self.files.contains(file))
    }

    pub(crate) fn seams_in_file(&self, file: &Path) -> Result<Vec<RepoSeam>, String> {
        seams_from_index_files(std::slice::from_ref(&file.to_path_buf()), &self.index)
    }

    fn seams_in_file_with_context<'index>(
        &'index self,
        file: &Path,
    ) -> Result<
        (
            Vec<RepoSeam>,
            Option<test_grip_evidence::CompactGripContext<'index>>,
        ),
        String,
    > {
        seams_from_index_files_with_context(std::slice::from_ref(&file.to_path_buf()), &self.index)
    }

    pub(crate) fn classify_in_file(&self, file: &Path) -> Result<Vec<ClassifiedSeam>, String> {
        let (seams, shared_context) = self.seams_in_file_with_context(file)?;
        let (evidence, evidence_limitations) =
            test_grip_evidence::evidence_for_seams_reporting_failure_with_shared_context(
                &seams,
                &self.index,
                shared_context,
            )?;
        require_complete_evidence(&evidence_limitations, "in-file seam classification")?;
        Ok(seam_classification::classify_seams(&seams, &evidence))
    }
}

/// The seams of one Rust file from a parse of that file alone, with no
/// workspace index, test evidence, or classification (#5471), over a
/// shared invocation-scoped [`FileSeamIndex`] (#8547). The seam fields
/// (file, owner, kind, offset, expression) come from the file's own
/// facts, so they and the seam ids match the workspace inventory's. A
/// file that does not seed production findings has no seams here, as in
/// the workspace inventory. The production-role gate runs exactly as
/// the unshared builder's, and the index is built (and stored for the
/// next consumer) only when the shared one does not already cover
/// `file`; with no shared index this is the historical single-file
/// builder.
pub(crate) fn scoped_file_seams(
    root: &Path,
    config: &RiprConfig,
    file: &Path,
    seam_index: &mut Option<FileSeamIndex>,
) -> Result<Vec<RepoSeam>, String> {
    let context = production_role_context(root, config, std::iter::once(file));
    if !workspace::seeds_repo_seams(file, &context) {
        return Ok(Vec::new());
    }
    if let Some(index) = seam_index
        .as_ref()
        .filter(|index| index.covers(std::slice::from_ref(&file.to_path_buf())))
    {
        return index.seams_in_file(file);
    }
    let built = FileSeamIndex::build(root, config, std::slice::from_ref(&file.to_path_buf()))?;
    let seams = built.seams_in_file(file)?;
    *seam_index = Some(built);
    Ok(seams)
}

/// Where [`locate_seam_file_at_with_config`] found a seam.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct SeamLocation {
    /// Root-relative production file that declares the seam.
    pub(crate) file: PathBuf,
    /// Whether the capped workspace inventory holds this seam: the cap keeps
    /// the smallest `SeamSortKey`s, so this is the seam's rank against the
    /// effective `repo_exposure_seam_limit`. Consumers that still read the
    /// capped inventory (the repair packet's before phase) cannot find a seam
    /// for which this is `false`.
    pub(crate) within_inventory_limit: bool,
}

/// The production file that declares `seam_id`, or `None` when no seam has
/// that id (#14369). A seam id is repo-wide, so this walks every production
/// seam with no exposure seam limit: the capped classified inventory holds
/// only a prefix of a large workspace, and a seam id past that prefix (any
/// changed seam `ripr check` reports, for example) would otherwise be
/// unresolvable. Locating a seam needs no test-grip evidence, so the walk
/// reads only cached file facts; the caller then runs the file-scoped
/// classification for the file it names.
pub(crate) fn locate_seam_file_at_with_config(
    root: &Path,
    config: &RiprConfig,
    seam_id: &str,
) -> Result<Option<SeamLocation>, String> {
    let limit = repo_exposure_seam_limit()?.map(|(limit, _)| limit);
    let state = collect_workspace_state(root, config)?;
    let production_files = production_files_from_state_with_role(&state, config);
    let mut cached = state.build_index(config)?;
    rust_index::apply_oracle_policy(&mut cached.index, config.oracles());
    cancellation::checkpoint()?;
    #[cfg(test)]
    SEAM_FILE_LOCATIONS.with(|count| count.set(count.get() + 1));
    let seams = seams_from_index_files(&production_files, &cached.index)?;
    let Some(target) = seams.iter().find(|seam| seam.id().as_str() == seam_id) else {
        return Ok(None);
    };
    let target_key = SeamSortKey::of(target);
    // Unique keys that sort before the seam: the capped inventory keeps the
    // first `limit` of them, so the seam is inside it exactly when fewer than
    // `limit` precede it.
    let preceding = seams
        .iter()
        .map(SeamSortKey::of)
        .filter(|key| *key < target_key)
        .collect::<HashSet<_>>()
        .len();
    Ok(Some(SeamLocation {
        file: target.file().to_path_buf(),
        within_inventory_limit: limit.is_none_or(|limit| preceding < limit),
    }))
}

#[cfg(test)]
thread_local! {
    pub(crate) static WORKSPACE_SEAMS_CLASSIFIED: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
    /// Whole-workspace classified inventories started on this thread.
    pub(crate) static WORKSPACE_CLASSIFIED_INVENTORIES: std::cell::Cell<usize> =
        const { std::cell::Cell::new(0) };
    /// Uncapped seam-id walks [`locate_seam_file_at_with_config`] ran on this
    /// thread.
    pub(crate) static SEAM_FILE_LOCATIONS: std::cell::Cell<usize> =
        const { std::cell::Cell::new(0) };
}

/// Classify only the seams in `file`, gathering test-grip evidence from a
/// bounded index of `file` plus `evidence_files` — the files a caller
/// already knows carry the relevant finding's related tests (#8320).
/// Unlike the diff-scoped inventory this never builds a workspace-wide
/// index or evidence context: evidence for these seams comes only from
/// the named files, so a seam gripped solely by a test outside them can
/// classify as a gap here where the full inventory would not. Callers
/// must therefore treat a route admitted from this scope as bounded
/// evidence and fail closed when the scope cannot decide, never as a
/// workspace-wide eligibility proof.
/// The shared-index form of the bounded classification above (#8547):
/// gate and file set are identical to the unshared builder's; the index
/// is built (and stored for the next consumer) only when the shared one
/// does not already cover the whole set. With no shared index this is
/// the historical bounded builder.
pub(crate) fn classify_seams_in_file_with_shared_index(
    root: &Path,
    config: &RiprConfig,
    file: &Path,
    evidence_files: &[PathBuf],
    seam_index: &mut Option<FileSeamIndex>,
    owner_receipt: Option<&super::match_arm_scope::MatchArmOwnerReceipt>,
) -> Result<Vec<ClassifiedSeam>, String> {
    let context = production_role_context(root, config, std::iter::once(file));
    if !workspace::seeds_repo_seams(file, &context) {
        return Ok(Vec::new());
    }
    let mut files = vec![file.to_path_buf()];
    for evidence_file in evidence_files {
        if !files.contains(evidence_file) {
            files.push(evidence_file.clone());
        }
    }
    if let Some(index) = seam_index.as_ref().filter(|index| index.covers(&files)) {
        if owner_receipt.is_some_and(|receipt| !receipt.matches_index(&index.index)) {
            return Err("bounded match-arm owner authority source mismatch".to_string());
        }
        return index.classify_in_file(file);
    }
    let built = FileSeamIndex::build(root, config, &files)?;
    if owner_receipt.is_some_and(|receipt| !receipt.matches_index(&built.index)) {
        return Err("bounded match-arm owner authority source mismatch".to_string());
    }
    let classified = built.classify_in_file(file)?;
    *seam_index = Some(built);
    Ok(classified)
}

fn seams_from_index_files(
    production_files: &[PathBuf],
    index: &RustIndex,
) -> Result<Vec<RepoSeam>, String> {
    Ok(seams_from_index_files_with_context(production_files, index)?.0)
}

fn seams_from_index_files_with_context<'index>(
    production_files: &[PathBuf],
    index: &'index RustIndex,
) -> Result<
    (
        Vec<RepoSeam>,
        Option<test_grip_evidence::CompactGripContext<'index>>,
    ),
    String,
> {
    let mut seams: Vec<RepoSeam> = Vec::new();
    let admission = FieldSeamAdmission::new(index);

    // Iterate `production_files` in caller-given order, but the final
    // sort below makes the output independent of that order anyway.
    for path in production_files {
        let Some(facts) = index.files().get(path) else {
            continue;
        };
        if facts.probe_shapes.is_empty() {
            continue;
        }
        let owners = FileOwners {
            lookup: rust_index::FileOwnerLookup::with_source(facts.functions.iter(), &facts.source),
            // #15000: one owner opt-out decision per file, the same one diff
            // scope applies, so a seam inside a skipped `impl`, `trait`,
            // inline module or file is withheld like a fn-level one.
            opt_outs: owner_opt_out::FileOwnerOptOuts::decide(
                &facts.source,
                facts.used_lexical_fallback,
                facts.functions.iter(),
            ),
        };
        // One line index per file: span derivation reuses it for every shape
        // instead of rescanning the source per seam.
        let line_starts = build_line_starts(&facts.source);
        let crlf_pairs = CrlfPairPositions::build(&facts.source);
        let arm_ranges = match_arm_source_ranges(&facts.source, &facts.probe_shapes);
        let twins = rust_index::error_path_twins(&facts.probe_shapes, &facts.source);
        for (shape, twin) in facts.probe_shapes.iter().zip(twins) {
            if twin {
                continue;
            }
            let Some((seam, owner)) = build_seam_from_shape(
                path,
                shape,
                &owners,
                &facts.source,
                &line_starts,
                &crlf_pairs,
                &arm_ranges,
            ) else {
                continue;
            };
            if admission.admits(&seam, &facts.source, owner)? {
                seams.push(seam);
            }
        }
    }

    // Stable order: file, byte offset, kind, owner — matches the
    // canonical seam ID fields exactly so the sort key and the dedup
    // key agree. Without `owner` in the sort, two seams with the same
    // (file, byte_offset, kind) but different owners would still be
    // adjacent after sorting (one byte belongs to one function), but
    // having the keys aligned makes the contract explicit.
    seams.sort_by(|a, b| {
        a.file()
            .cmp(b.file())
            .then(a.byte_offset().cmp(&b.byte_offset()))
            .then(a.kind().as_str().cmp(b.kind().as_str()))
            .then(a.owner().cmp(b.owner()))
    });

    // Two probe shapes can land at the same byte offset with the same
    // kind (e.g., a predicate counted by multiple traversal passes).
    // Dedup by canonical seam fields so the output is set-like.
    seams.dedup_by(|a, b| {
        a.file() == b.file()
            && a.byte_offset() == b.byte_offset()
            && a.kind() == b.kind()
            && a.owner() == b.owner()
    });

    Ok((seams, admission.into_shared_context()))
}

/// Canonical sort identity shared by the legacy full sort and the bounded
/// collector (issue #4997): file, byte offset, kind as displayed, owner.
/// Derived field order matches the legacy comparator exactly, so a bounded
/// prefix equals the legacy sorted prefix.
#[derive(Clone, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
struct SeamSortKey {
    file: PathBuf,
    byte_offset: usize,
    kind: String,
    owner: String,
}

impl SeamSortKey {
    fn of(seam: &RepoSeam) -> Self {
        Self {
            file: seam.file().to_path_buf(),
            byte_offset: seam.byte_offset(),
            kind: seam.kind().as_str().to_string(),
            owner: seam.owner().to_string(),
        }
    }
}

/// Bounded top-K seam collector (issue #4997). Retains at most K live
/// seam objects: duplicates never consume a slot and never inflate the
/// unique total, and a later-discovered seam that sorts before the retained
/// frontier displaces it. `total_unique` counts deduplicated seams exactly
/// like the legacy post-dedup length, and `peak_retained` records the
/// maximum live retained objects so tests pin the bound.
///
/// Exact totals with eviction fundamentally require remembering evicted
/// identities: a dropped seam seen again must still count as seen, so the
/// collector keeps one compact dedup key per unique seam (path, offset,
/// kind, owner strings only — no expression or discriminator payloads).
/// That key set scales with the unique count while live seam objects stay
/// within K; the high-cardinality instrument pins the live-object side.
struct BoundedSeamCollector {
    retained: BTreeMap<SeamSortKey, RepoSeam>,
    seen: HashSet<SeamSortKey>,
    total_unique: usize,
    limit: Option<usize>,
    peak_retained: usize,
}

impl BoundedSeamCollector {
    fn new(limit: Option<usize>) -> Self {
        Self {
            retained: BTreeMap::new(),
            seen: HashSet::new(),
            total_unique: 0,
            limit,
            peak_retained: 0,
        }
    }

    fn push(&mut self, seam: RepoSeam) {
        let key = SeamSortKey::of(&seam);
        if !self.seen.insert(key.clone()) {
            return;
        }
        self.total_unique += 1;
        match self.limit {
            None => {
                self.retained.insert(key, seam);
            }
            Some(cap) => {
                if self.retained.len() < cap {
                    self.retained.insert(key, seam);
                } else if let Some((frontier, _)) = self.retained.last_key_value() {
                    // Strictly-before-frontier displaces; equal keys are
                    // duplicates and were already skipped above.
                    if key < *frontier {
                        self.retained.pop_last();
                        self.retained.insert(key, seam);
                    }
                }
            }
        }
        self.peak_retained = self.peak_retained.max(self.retained.len());
    }

    fn finish(self) -> BoundedSeamInventory {
        BoundedSeamInventory {
            seams: self.retained.into_values().collect(),
            total_unique: self.total_unique,
            peak_retained: self.peak_retained,
        }
    }
}

/// Bounded inventory result: the retained canonical prefix, the exact
/// deduplicated total (for limit disclosure), and the peak live retained
/// objects observed while building.
pub(crate) struct BoundedSeamInventory {
    pub(crate) seams: Vec<RepoSeam>,
    pub(crate) total_unique: usize,
    pub(crate) peak_retained: usize,
}

/// Bounded twin of [`inventory_seams_from_index`] (issue #4997): visits
/// every probe shape in the same order with the same index-level
/// disclosures and the same seam construction, but retains at most K seam
/// objects instead of materializing the full vector before truncation.
/// With `limit: None` the retained set equals the legacy output exactly.
pub(crate) fn inventory_seams_from_index_bounded(
    production_files: &[PathBuf],
    index: &RustIndex,
    limit: Option<usize>,
) -> Result<BoundedSeamInventory, String> {
    Ok(inventory_seams_from_index_bounded_with_context(production_files, index, limit)?.0)
}

/// [`inventory_seams_from_index_bounded`] plus the field admission's grip
/// context when admission built one (Wave F2a; see
/// [`inventory_seams_from_index_checked_with_context`]).
pub(crate) fn inventory_seams_from_index_bounded_with_context<'index>(
    production_files: &[PathBuf],
    index: &'index RustIndex,
    limit: Option<usize>,
) -> Result<
    (
        BoundedSeamInventory,
        Option<test_grip_evidence::CompactGripContext<'index>>,
    ),
    String,
> {
    if let Some(disclosure) = rust_index::lexical_fallback_disclosure(index) {
        eprintln!("{disclosure}");
    }
    rust_index::eprint_index_limit_disclosures(index);
    let mut collector = BoundedSeamCollector::new(limit);
    let shared_context = visit_inventory_seams(production_files, index, |seam| {
        collector.push(seam);
        Ok(())
    })?;
    Ok((collector.finish(), shared_context))
}

/// Shared construction authority; callers choose retention and publication.
/// Returns the field admission's grip context when admission built one, so
/// the evidence pass can reuse it (Wave F2a).
fn visit_inventory_seams<'index>(
    production_files: &[PathBuf],
    index: &'index RustIndex,
    mut visit: impl FnMut(RepoSeam) -> Result<(), String>,
) -> Result<Option<test_grip_evidence::CompactGripContext<'index>>, String> {
    let admission = FieldSeamAdmission::new(index);
    for file in production_files {
        cancellation::checkpoint()?;
        let Some(facts) = index.files().get(file) else {
            continue;
        };
        if facts.probe_shapes.is_empty() {
            continue;
        }
        let owners = FileOwners {
            lookup: rust_index::FileOwnerLookup::with_source(facts.functions.iter(), &facts.source),
            // #15000: one owner opt-out decision per file, the same one diff
            // scope applies, so a seam inside a skipped `impl`, `trait`,
            // inline module or file is withheld like a fn-level one.
            opt_outs: owner_opt_out::FileOwnerOptOuts::decide(
                &facts.source,
                facts.used_lexical_fallback,
                facts.functions.iter(),
            ),
        };
        // One line index per file: span derivation reuses it for every shape
        // instead of rescanning the source per seam.
        let line_starts = build_line_starts(&facts.source);
        let crlf_pairs = CrlfPairPositions::build(&facts.source);
        let arm_ranges = match_arm_source_ranges(&facts.source, &facts.probe_shapes);
        let twins = rust_index::error_path_twins(&facts.probe_shapes, &facts.source);
        for (shape, twin) in facts.probe_shapes.iter().zip(twins) {
            cancellation::checkpoint()?;
            if twin {
                continue;
            }
            if let Some((seam, owner)) = build_seam_from_shape(
                file,
                shape,
                &owners,
                &facts.source,
                &line_starts,
                &crlf_pairs,
                &arm_ranges,
            ) && admission.admits(&seam, &facts.source, owner)?
            {
                visit(seam)?;
            }
        }
    }
    Ok(admission.into_shared_context())
}

/// Test-only entry that feeds pre-built seams through the bounded
/// collector core, mirroring `apply_repo_exposure_seam_limit_for_test`.
#[cfg(test)]
fn bounded_seams_from_shapes_for_test(
    seams: Vec<RepoSeam>,
    limit: Option<usize>,
) -> Result<BoundedSeamInventory, String> {
    let mut collector = BoundedSeamCollector::new(limit);
    for seam in seams {
        collector.push(seam);
    }
    Ok(collector.finish())
}

fn match_arm_source_ranges(
    source: &str,
    shapes: &[ProbeShapeFact],
) -> BTreeMap<usize, (usize, usize)> {
    if shapes
        .iter()
        .any(|shape| shape.kind == ProbeShapeKind::MatchArm)
    {
        super::syntax::ra::match_arm_source_ranges(source)
    } else {
        BTreeMap::new()
    }
}

/// The most owner-name mentions the placed weak reads of one seam may hold: a
/// dozen related tests, a few mentions each.
const MAX_PLACED_OWNER_MENTIONS: usize = 36;

/// Admits a non-public written field's seam (#11870) only when the owner's
/// file declares the field, a relational assertion names it, and the seam's own
/// evidence carries the weak-read start fact. Any other write of a private or `pub(crate)` field stays ungraded, since
/// its tests observe it through a getter or `Display` and a missing direct
/// read is no gap. Every other seam is admitted. The evidence pass later
/// grades an admitted seam over its ranked related tests, as for any seam.
struct FieldSeamAdmission<'a> {
    index: &'a RustIndex,
    /// Every name read after a `.` in a relational or `assert_ne!` assertion
    /// of any test: the start needs `<binding>.<field>` weakly read in some
    /// test, so a field no such assertion names is never graded and costs no
    /// evidence pass.
    read_names: std::cell::OnceCell<std::collections::BTreeSet<String>>,
    /// The grip context for the exact start check, built on first need.
    context: std::cell::OnceCell<test_grip_evidence::CompactGripContext<'a>>,
    /// One parse of each file's struct declarations.
    tables: std::cell::RefCell<BTreeMap<PathBuf, Option<crate::analysis::classify::FieldTable>>>,
}

impl<'a> FieldSeamAdmission<'a> {
    fn new(index: &'a RustIndex) -> Self {
        Self {
            index,
            read_names: std::cell::OnceCell::new(),
            context: std::cell::OnceCell::new(),
            tables: std::cell::RefCell::new(BTreeMap::new()),
        }
    }

    /// The grip context admission built on first need, if any, for reuse by
    /// the evidence pass over the admitted seams (Wave F2a).
    fn into_shared_context(self) -> Option<test_grip_evidence::CompactGripContext<'a>> {
        self.context.into_inner()
    }

    fn some_test_reads_weakly(&self, field: &str) -> bool {
        self.read_names
            .get_or_init(|| {
                let mut names = std::collections::BTreeSet::new();
                for test in self.index.tests().iter() {
                    for assertion in test.assertions.iter() {
                        let masked =
                            crate::analysis::extract::mask_comments_and_strings(&assertion.text);
                        if !(masked.contains("assert_ne")
                            || masked.contains(['<', '>'])
                            || masked.contains("!="))
                        {
                            continue;
                        }
                        let mut rest = masked.as_str();
                        while let Some(dot) = rest.find('.') {
                            rest = &rest[dot + 1..];
                            let end = rest
                                .find(|ch: char| !(ch.is_alphanumeric() || ch == '_'))
                                .unwrap_or(rest.len());
                            if end > 0 {
                                names.insert(rest[..end].to_string());
                            }
                        }
                    }
                }
                names
            })
            .contains(field)
    }

    /// Whether the owner's file declares `field` on the owner's impl type
    /// (one parse per file).
    fn field_declared(
        &self,
        file: &Path,
        source: &str,
        owner: &rust_index::FunctionSummary,
        field: &str,
    ) -> bool {
        self.tables
            .borrow_mut()
            .entry(file.to_path_buf())
            .or_insert_with(|| crate::analysis::classify::FieldTable::parse(source))
            .as_ref()
            .and_then(|table| table.reach(&owner.impl_context, field))
            .is_some()
    }

    fn admits(
        &self,
        seam: &RepoSeam,
        source: &str,
        owner: &rust_index::FunctionSummary,
    ) -> Result<bool, String> {
        if !written_field_is_nonpublic(seam, source) {
            return Ok(true);
        }
        cancellation::checkpoint()?;
        // The owner's file must show the field's declaration, so its reach is
        // known; an undeclared one, or one no relational assertion reads,
        // stays ungraded.
        let RequiredDiscriminator::FieldValue { field } = seam.required_discriminator() else {
            return Ok(false);
        };
        // Cheap necessary conditions first; the exact start (the seam's own
        // evidence over every test that runs the owner) decides last, so an
        // admitted seam always carries the start fact and admission is never
        // looser than the start. A name mentioned more often than a handful of
        // placed tests could account for cannot start (one index lookup).
        if !(self.field_declared(seam.file(), source, owner, field)
            && self.some_test_reads_weakly(field)
            && crate::analysis::classify::owner_name_mentions(self.index, &owner.name)
                <= MAX_PLACED_OWNER_MENTIONS)
        {
            return Ok(false);
        }
        let context = self
            .context
            .get_or_init(|| test_grip_evidence::CompactGripContext::new(self.index));
        let evidence = test_grip_evidence::compact_evidence_for_seam(seam, context);
        cancellation::checkpoint()?;
        Ok(!evidence.missing_discriminators.is_empty())
    }
}

/// Whether `seam` is a `self.<field> = ..` write whose field this file does
/// not declare plain `pub`.
fn written_field_is_nonpublic(seam: &RepoSeam, source: &str) -> bool {
    seam.kind() == SeamKind::FieldConstruction
        && crate::analysis::classify::field_assignment_target(seam.expression()).is_some()
        && matches!(
            seam.required_discriminator(),
            RequiredDiscriminator::FieldValue { field } if !field_declared_public(source, field)
        )
}

/// One production file's owner resolution: the line lookup and the owner
/// opt-out decision (#14139, #15000) over the same indexed functions.
struct FileOwners<'a> {
    lookup: rust_index::FileOwnerLookup<'a>,
    opt_outs: owner_opt_out::FileOwnerOptOuts,
}

fn build_seam_from_shape<'a>(
    path: &Path,
    shape: &ProbeShapeFact,
    owners: &FileOwners<'a>,
    source: &str,
    line_starts: &[usize],
    crlf_pairs: &CrlfPairPositions,
    arm_ranges: &BTreeMap<usize, (usize, usize)>,
) -> Option<(RepoSeam, &'a rust_index::FunctionSummary)> {
    let kind = seam_kind_from_probe_shape(shape.kind)?;
    // Shape coordinates, rather than the last function on a shared line,
    // bind both production eligibility and every downstream owner consumer.
    let owner_fact = owners.lookup.production_owner_for_shape(shape)?;
    // RIPR-SPEC-0228 field writes (`self.count += 1`) get a seam only where
    // the diff-side rule (`assigned_field_path`) reads the write as the
    // owner's last word on one plain `self` field; that field is the
    // required check, graded only by the exact-read rule (#11398). Any other
    // field write stays a diff-scope probe: repo-scope grading has no read
    // rule for it, so it would grade a well-tested write as weakly gripped.
    let written_field = if kind == SeamKind::FieldConstruction
        && crate::analysis::classify::field_assignment_target(&shape.text).is_some()
    {
        Some(written_field_of_shape(owner_fact, shape)?)
    } else {
        None
    };
    // A call whose value feeds a consumer cannot be deleted without breaking
    // the build, so no mutant asks whether tests notice it is gone. The
    // consumer's predicate, return or error seam carries that behavior
    // (#6677). Diff-scope `call_deletion` probes are unchanged.
    if kind == SeamKind::CallPresence && shape.value_consumed {
        return None;
    }
    // `FunctionFact.id` is built from `path.display()`, which uses native
    // separators (`\` on Windows, `/` elsewhere). Normalize so seam IDs
    // are stable across platforms.
    let owner = owner_fact.id.0.replace('\\', "/");
    let expression = shape.text.clone();
    let required_discriminator = match written_field {
        Some(field) => RequiredDiscriminator::FieldValue { field },
        None => required_discriminator_for(kind, &expression),
    };
    let expected_sink = if kind == SeamKind::PredicateBoundary
        && crate::analysis::classify::predicate_branch_side_effect_only_in_body(
            owner_fact.body.as_str(),
            owner_fact.start_line,
            shape.start_line(),
        ) {
        ExpectedSink::SideEffect
    } else {
        expected_sink_for(kind)
    };
    let owner_call = OwnerCallShape::from_function(owner_fact);
    // The ID hashes the line-ending-normalized logical offset (#7203): a
    // CRLF working tree and an LF checkout of the same commit must produce
    // one seam ID. The stored offset stays raw for rendering and spans.
    let seam = RepoSeam::new_in_source(
        path,
        owner,
        kind,
        shape.start_byte(),
        shape.start_line(),
        expression,
        required_discriminator,
        expected_sink,
        crlf_pairs,
    )
    .with_owner_call(owner_call)
    .with_source_lines(shape.source_lines())
    // #14139, #15000: the one owner opt-out decision (the owner's own
    // parser-backed attributes, then its enclosing `fn`, `impl`, `trait`,
    // inline module and file); a lexically read owner has none and is never
    // opted out. Owners are resolved by line, so the decision attaches only
    // when no other function starts or ends on the shape's lines: a shape on
    // a line shared with another function keeps reporting rather than
    // inherit a neighbour's opt-out.
    .with_owner_opt_out(
        if owners
            .lookup
            .owns_lines_alone(owner_fact, shape.start_line(), shape.end_line())
        {
            owners.opt_outs.reason(owner_fact)
        } else {
            None
        },
    );
    // #12061: a field write is read back from the receiver only when the
    // owner borrows it; record which so every surface words the read alike.
    let seam = if kind == SeamKind::FieldConstruction
        && crate::analysis::classify::field_assignment_target(seam.expression()).is_some()
    {
        let borrows = crate::analysis::classify::owner_receiver_borrow(owner_fact.body.as_str());
        seam.with_owner_borrows_receiver(borrows)
    } else {
        seam
    };
    // Span geometry is additional precision: when derivation fails (stale or
    // mismatched source), the seam keeps line-only behavior rather than
    // carrying wrong coordinates. An arm's token range is its identity,
    // not its coverage: use the separately parsed pattern-through-body range.
    // The `match` keyword shape has no arm range and remains line-only.
    let (start_line, start_byte, end_byte) = if shape.kind == ProbeShapeKind::MatchArm {
        let Some(&(start, end)) = arm_ranges.get(&shape.start_byte()) else {
            return Some((seam, owner_fact));
        };
        (
            line_starts.partition_point(|offset| *offset <= start),
            start,
            end,
        )
    } else {
        (shape.start_line(), shape.start_byte(), shape.end_byte())
    };
    match byte_span_to_lines_with_starts(source, line_starts, start_line, start_byte, end_byte) {
        Some(span) => Some((seam.with_span(span), owner_fact)),
        None => Some((seam, owner_fact)),
    }
}

/// The `self` field a field-write shape leaves as its owner's last word on it
/// (#11398): the diff probe's own rule, with no method resolution available
/// here, so a later `self.m()` call counts as a possible write and the shape
/// gets no seam. Only a plain one-segment field qualifies, since the read rule
/// names the field by that one word. A field this file does not declare plain
/// `pub` is admitted by [`FieldSeamAdmission`] (#11870), not here.
fn written_field_of_shape(
    owner: &crate::analysis::facts::FunctionFact,
    shape: &ProbeShapeFact,
) -> Option<String> {
    crate::analysis::classify::assigned_field_path(
        owner.body.as_str(),
        owner.start_line,
        shape.start_line(),
        &shape.text,
        &|_| None,
    )
    .filter(|path| !path.contains('.'))
}

/// Whether this file declares `field` with plain `pub` visibility (a scoped
/// `pub(crate)` field is out of reach of a test under `tests/`). The seam's required check is a test read of the
/// field, which only a field a test can name makes possible: a private field
/// is observed through a getter, `Display` or another method, so a missing
/// direct read is not a gap a test author can close and grading it would call
/// a well-observed write weakly gripped (the pilot ranking put bytesize's
/// private `format` setters first, #11398). A declaration this file does not
/// show stays ungraded, the fail-closed side.
fn field_declared_public(source: &str, field: &str) -> bool {
    source.match_indices("pub").any(|(at, _)| {
        let word_start = source[..at]
            .chars()
            .next_back()
            .is_none_or(|before| !(before.is_alphanumeric() || before == '_'));
        let rest = &source[at + 3..];
        let Some(after_name) = rest
            .strip_prefix(char::is_whitespace)
            .map(str::trim_start)
            .and_then(|named| named.strip_prefix(field))
        else {
            return false;
        };
        let after_name = after_name.trim_start();
        word_start && after_name.starts_with(':') && !after_name.starts_with("::")
    })
}

/// The seam kind a `ripr check` finding's probe family names (#5471). Probe
/// families and probe shapes share one vocabulary (`predicate`,
/// `return_value`, `error_path`, `match_arm`, ...), so this is the shape
/// mapping; every family a stub route prints maps to exactly one kind.
/// `None` for `static_unknown` and unknown names.
pub(crate) fn seam_kind_for_probe_family(family: &str) -> Option<SeamKind> {
    [
        ProbeShapeKind::Predicate,
        ProbeShapeKind::ReturnValue,
        ProbeShapeKind::ErrorPath,
        ProbeShapeKind::CallDeletion,
        ProbeShapeKind::FieldConstruction,
        ProbeShapeKind::SideEffect,
        ProbeShapeKind::MatchArm,
        ProbeShapeKind::UnsafeBoundary,
    ]
    .into_iter()
    .find(|kind| kind.as_str() == family)
    .and_then(seam_kind_from_probe_shape)
}

/// The `ripr agent stub --kind` probe family a seam of `kind` answers to: the
/// inverse of [`seam_kind_for_probe_family`], so a printed stub command
/// selects the seam it was printed for (#10978).
pub(crate) fn probe_family_for_seam_kind(kind: SeamKind) -> &'static str {
    match kind {
        SeamKind::PredicateBoundary => ProbeShapeKind::Predicate.as_str(),
        SeamKind::ReturnValue => ProbeShapeKind::ReturnValue.as_str(),
        SeamKind::ErrorVariant => ProbeShapeKind::ErrorPath.as_str(),
        SeamKind::FieldConstruction => ProbeShapeKind::FieldConstruction.as_str(),
        SeamKind::SideEffect => ProbeShapeKind::SideEffect.as_str(),
        SeamKind::MatchArm => ProbeShapeKind::MatchArm.as_str(),
        SeamKind::CallPresence => ProbeShapeKind::CallDeletion.as_str(),
    }
}

fn seam_kind_from_probe_shape(kind: ProbeShapeKind) -> Option<SeamKind> {
    match kind {
        ProbeShapeKind::Predicate => Some(SeamKind::PredicateBoundary),
        ProbeShapeKind::ReturnValue => Some(SeamKind::ReturnValue),
        ProbeShapeKind::ErrorPath => Some(SeamKind::ErrorVariant),
        ProbeShapeKind::FieldConstruction => Some(SeamKind::FieldConstruction),
        ProbeShapeKind::SideEffect => Some(SeamKind::SideEffect),
        ProbeShapeKind::MatchArm => Some(SeamKind::MatchArm),
        // The diff-scoped probe shape "call_deletion" represents the
        // syntax of a call site. In repo scope the same shape is the
        // seam asking "are tests verifying this call happens at all?"
        // — i.e. `SeamKind::CallPresence`.
        ProbeShapeKind::CallDeletion => Some(SeamKind::CallPresence),
        // Unsafe boundaries never become seams; the caller skips them.
        ProbeShapeKind::UnsafeBoundary => None,
    }
}

fn required_discriminator_for(kind: SeamKind, expression: &str) -> RequiredDiscriminator {
    match kind {
        SeamKind::PredicateBoundary => RequiredDiscriminator::BoundaryValue {
            description: expression.to_string(),
        },
        SeamKind::ErrorVariant => RequiredDiscriminator::ErrorVariant {
            // Store the producer-owned identity, not the surrounding return
            // expression. Activation evidence and route compatibility both
            // speak in terms of the exact error variant. Preserve an
            // unparseable expression so downstream checks remain fail-closed.
            // `changed_error_variant` is the shared diff/repo identity owner,
            // so an `ok_or(Type::Variant)?` line (#6695) is variant-gated here
            // exactly as the diff-mode reveal gate gates it.
            variant: changed_error_variant(expression).unwrap_or_else(|| expression.to_string()),
        },
        SeamKind::ReturnValue => RequiredDiscriminator::ReturnValue {
            description: expression.to_string(),
        },
        SeamKind::FieldConstruction => RequiredDiscriminator::FieldValue {
            field: expression.to_string(),
        },
        SeamKind::SideEffect => RequiredDiscriminator::Effect {
            sink: expression.to_string(),
        },
        SeamKind::MatchArm => RequiredDiscriminator::MatchArmTaken {
            arm: expression.to_string(),
        },
        SeamKind::CallPresence => RequiredDiscriminator::CallSite {
            target: expression.to_string(),
        },
    }
}

fn expected_sink_for(kind: SeamKind) -> ExpectedSink {
    match kind {
        SeamKind::PredicateBoundary | SeamKind::ReturnValue | SeamKind::MatchArm => {
            ExpectedSink::ReturnValue
        }
        SeamKind::ErrorVariant => ExpectedSink::ErrorChannel,
        SeamKind::FieldConstruction => ExpectedSink::OutputField,
        SeamKind::SideEffect | SeamKind::CallPresence => ExpectedSink::SideEffect,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::analysis::facts::FunctionSourceRole;

    /// The compact walk runs on the rayon pool. Its records must be the
    /// serial per-seam projection's records, in input order, so the compact
    /// cache family and summary-json are unchanged by the schedule.
    #[test]
    fn parallel_compact_classification_matches_the_serial_projection() -> Result<(), String> {
        let mut production = Vec::new();
        let mut files: Vec<(PathBuf, String)> = Vec::new();
        for file in 0..12 {
            let mut source = String::new();
            let mut tests = String::new();
            for item in 0..8 {
                let name = format!("value_{file}_{item}");
                source.push_str(&format!(
                    "pub fn {name}(input: i32) -> i32 {{ if input > {item} {{ input + {file} }} else {{ {item} }} }}\n"
                ));
                // Every other owner gets an exact-value test, so the walk
                // yields more than one class and a reordering is visible.
                if item % 2 == 0 {
                    tests.push_str(&format!(
                        "#[test] fn reads_{name}() {{ assert_eq!({name}(100), {}); }}\n",
                        100 + file
                    ));
                }
            }
            let path = PathBuf::from(format!("src/unit_{file}.rs"));
            production.push(path.clone());
            files.push((path, source));
            files.push((PathBuf::from(format!("tests/unit_{file}.rs")), tests));
        }
        let borrowed: Vec<(PathBuf, &str)> = files
            .iter()
            .map(|(path, source)| (path.clone(), source.as_str()))
            .collect();
        // `index_from_files` registers functions only; the related tests come
        // from the same summaries.
        let mut index = index_from_files(&borrowed)?;
        let adapter = RaRustSyntaxAdapter;
        for (path, source) in &borrowed {
            index.extend_tests(adapter.summarize_file(path, source)?.tests.iter().cloned());
        }
        let seams = inventory_seams_from_index(&production, &index);
        assert!(
            seams.len() >= 48,
            "fixture must give every pool worker several seams, found {}",
            seams.len()
        );

        let context = test_grip_evidence::CompactGripContext::new(&index);
        let serial: Vec<ClassifiedSeam> = seams
            .iter()
            .map(|seam| {
                let evidence = test_grip_evidence::compact_evidence_for_seam(seam, &context);
                let class = seam_classification::classify_seam(seam, &evidence);
                ClassifiedSeam {
                    evidence,
                    seam: seam.clone(),
                    class,
                }
            })
            .collect();
        let classes: BTreeSet<String> = serial
            .iter()
            .map(|entry| format!("{:?}", entry.class))
            .collect();
        assert!(
            classes.len() > 1,
            "fixture must classify into more than one class, found {classes:?}"
        );

        let render = |records: &[ClassifiedSeam]| {
            serde_json::to_string(records).map_err(|error| error.to_string())
        };
        let expected = render(&serial)?;
        for _ in 0..4 {
            let parallel = compact_classified_seams_from_seams(&seams, &index)?;
            let ids: Vec<&str> = parallel
                .iter()
                .map(|entry| entry.seam.id().as_str())
                .collect();
            let input_ids: Vec<&str> = seams.iter().map(|seam| seam.id().as_str()).collect();
            assert_eq!(ids, input_ids, "records must keep input order");
            assert_eq!(render(&parallel)?, expected);
        }
        Ok(())
    }

    #[test]
    fn compact_classification_refuses_deadline_before_publication() -> Result<(), String> {
        use std::sync::{
            Arc,
            atomic::{AtomicUsize, Ordering},
        };
        let path = PathBuf::from("src/value.rs");
        let index = index_from_files(&[
            (path.clone(), "pub fn value() -> i32 { 1 }"),
            (
                PathBuf::from("tests/value.rs"),
                "#[test] fn reads_value() { assert_eq!(value(), 1); }",
            ),
        ])?;
        let seams = inventory_seams_from_index(&[path], &index);
        assert_eq!(seams.len(), 1);
        let started = std::time::Instant::now();
        let calls = Arc::new(AtomicUsize::new(0));
        let clock = Arc::clone(&calls);
        let live = cancellation::AnalysisCancellationToken::with_budget(
            started,
            Duration::from_secs(1),
            Arc::new(move || {
                clock.fetch_add(1, Ordering::SeqCst);
                started
            }),
        );
        let complete = cancellation::with_token(&live, || {
            compact_classified_seams_from_seams(&seams, &index)
        })?;
        assert_eq!(complete.len(), 1);
        let consultations = calls.load(Ordering::SeqCst);
        assert!(
            consultations > 2,
            "must enter the relation walk before the publication guard"
        );
        let clock = Arc::new(AtomicUsize::new(0));
        let observations = Arc::clone(&clock);
        // The last live consultation is the post-computation guard. Expire
        // one consultation earlier, inside the compact computation, so the
        // guard must reject an already-interrupted result.
        let deadline = cancellation::AnalysisCancellationToken::with_budget(
            started,
            Duration::from_secs(1),
            Arc::new(move || {
                if observations.fetch_add(1, Ordering::SeqCst) >= consultations - 2 {
                    started + Duration::from_secs(1)
                } else {
                    started
                }
            }),
        );
        let result = cancellation::with_token(&deadline, || {
            compact_classified_seams_from_seams(&seams, &index)
        });
        assert!(
            result.is_err(),
            "interrupted compact evidence must not become classified output"
        );
        assert_eq!(
            deadline.observed_abort(),
            Some(cancellation::AnalysisAbortKind::DeadlineExceeded)
        );
        Ok(())
    }

    #[test]
    fn seam_facts_cache_miss_messages_name_each_family_walk() {
        assert!(
            seam_facts_cache_miss_message(false).contains("full classified walk"),
            "{}",
            seam_facts_cache_miss_message(false)
        );
        assert!(
            seam_facts_cache_miss_message(true).contains("compact classified walk"),
            "{}",
            seam_facts_cache_miss_message(true)
        );
    }

    #[test]
    fn cache_receipt_retains_producer_order_and_portable_failure_rows() {
        let mut stats = FileFactCacheStats::zero_work();
        stats.record_store_failure(
            PathBuf::from("src/foo..rs"),
            super::super::seam_cache::FileFactStoreError {
                stage: super::super::seam_cache::FileFactStoreStage::Write,
                message: "portable failure".to_string(),
            },
        );
        stats.record_store_failure(
            PathBuf::from("src\\bar.rs"),
            super::super::seam_cache::FileFactStoreError {
                stage: super::super::seam_cache::FileFactStoreStage::Encode,
                message: "second failure".to_string(),
            },
        );
        let value = file_fact_cache_receipt(&stats);
        assert_eq!(value["store_errors"], 2);
        assert_eq!(value["store_failures"][0]["path"], "src/foo..rs");
        assert_eq!(value["store_failures"][0]["stage"], "write");
        // A backslash is a separator only on Windows; on Unix it is part of
        // the file name, and rewriting it would name a different file.
        let expected_bar = if cfg!(windows) {
            serde_json::json!("src/bar.rs")
        } else {
            serde_json::Value::Null
        };
        assert_eq!(value["store_failures"][1]["path"], expected_bar);
        assert_eq!(value["store_failures"][1]["stage"], "encode");
        assert_eq!(value["store_failures_dropped"], 0);
    }

    /// Host-path samples are assembled at run time so the repository's local
    /// context policy does not see a literal machine path in this source.
    fn host_text(template: &str) -> String {
        template
            .replace("<unix-home>", &format!("/{}/user", "home"))
            .replace("<win-home>", &format!("{}:{}Users{}user", 'C', '\\', '\\'))
    }

    #[test]
    fn cache_failure_projection_refuses_host_paths_and_preserves_safe_details() {
        let mut stats = FileFactCacheStats::zero_work();
        for (path, message) in [
            (
                "<unix-home>/cache/secret",
                "write <unix-home>/cache/secret failed",
            ),
            ("../outside.rs", "permission denied"),
            ("<win-home>\\cache", "write <win-home>\\cache failed"),
            ("src/lib.rs", "permission denied"),
        ] {
            stats.record_store_failure(
                PathBuf::from(host_text(path)),
                super::super::seam_cache::FileFactStoreError {
                    stage: super::super::seam_cache::FileFactStoreStage::Write,
                    message: host_text(message),
                },
            );
        }
        let receipt = file_fact_cache_receipt(&stats);
        let rows = &receipt["store_failures"];
        for index in 0..3 {
            assert!(rows[index]["path"].is_null());
        }
        assert_eq!(rows[3]["path"], "src/lib.rs");
        assert_eq!(rows[3]["error"], "permission denied");
        let rendered = format!("{receipt} {:?}", file_fact_store_failure_summary(&stats));
        assert!(!rendered.contains(&host_text("<unix-home>")));
        assert!(!rendered.contains("Users"));
    }

    #[test]
    fn cache_failure_error_preserves_eio_but_not_paths_beside_it() {
        #[cfg(target_os = "linux")]
        let eio = format!(
            "create file fact cache dir failed: {}",
            std::io::Error::from_raw_os_error(5)
        );
        #[cfg(target_os = "linux")]
        assert_eq!(portable_store_failure_error(&eio), eio);
        #[cfg(target_os = "linux")]
        {
            let remote = format!("write: {}", std::io::Error::from_raw_os_error(121));
            assert_eq!(portable_store_failure_error(&remote), remote);
            for errno in 1..=255 {
                let bare = std::io::Error::from_raw_os_error(errno).to_string();
                assert_eq!(portable_store_failure_error(&bare), bare, "errno {errno}");
                let detail = format!("write: {bare}");
                assert_eq!(
                    portable_store_failure_error(&detail),
                    detail,
                    "errno {errno}"
                );
            }
        }
        #[cfg(windows)]
        {
            let detail = format!("write: {}", std::io::Error::from_raw_os_error(1117));
            assert_eq!(portable_store_failure_error(&detail), detail);
        }
        for safe in [
            "permission denied (os error 13)",
            "No space left on device (os error 28)",
        ] {
            assert_eq!(portable_store_failure_error(safe), safe);
        }
        for unsafe_detail in [
            "write <unix-home>/cache failed",
            "write <win-home>\\cache failed",
            "write \\\\server\\share\\cache failed",
            "write ../outside/cache failed",
            "Input/output error (os error 5): <unix-home>/cache",
            "<unix-home>/Input/output error (os error 5)",
            "Remote I/O error (os error 121): \\\\server\\share",
            "C:private: Input/output error (os error 5)",
            "open <unix-home>: Input/output error (os error 5)",
            "Input/output error (os error 5): ../outside",
            "nested: context: Input/output error (os error 5)",
            "write: Input/output error (os error 99999999999999999999999)",
            "write: Input/output error (os error five)",
            "write: Input/output error (os error 5) <unix-home>",
        ] {
            assert_eq!(
                portable_store_failure_error(&host_text(unsafe_detail)),
                "details withheld: error contains a path separator"
            );
        }
    }

    #[test]
    fn merged_cache_failure_snapshots_keep_cap_order_and_denominator() {
        let mut merged = FileFactCacheStats::zero_work();
        for batch in 0..3 {
            let mut source = FileFactCacheStats::zero_work();
            for index in 0..if batch == 1 { 40 } else { 20 } {
                source.record_store_failure(
                    PathBuf::from(format!("src/{batch}-{index}.rs")),
                    super::super::seam_cache::FileFactStoreError {
                        stage: super::super::seam_cache::FileFactStoreStage::Write,
                        message: "blocked".to_string(),
                    },
                );
            }
            merged.merge_from(&source);
        }
        let receipt = file_fact_cache_receipt(&merged);
        assert_eq!(receipt["store_errors"], 80);
        assert_eq!(receipt["store_failures"].as_array().map(Vec::len), Some(32));
        assert_eq!(receipt["store_failures_dropped"], 48);
        assert_eq!(receipt["store_failures"][0]["path"], "src/0-0.rs");
        assert_eq!(receipt["store_failures"][31]["path"], "src/1-11.rs");
    }

    #[test]
    fn ordinary_store_failure_summary_is_bounded_and_silent_when_healthy() {
        assert!(file_fact_store_failure_summary(&FileFactCacheStats::zero_work()).is_empty());
        let mut stats = FileFactCacheStats::zero_work();
        for index in 0..40 {
            stats.record_store_failure(
                PathBuf::from(format!("src/f{index}.rs")),
                super::super::seam_cache::FileFactStoreError {
                    stage: super::super::seam_cache::FileFactStoreStage::CreateDir,
                    message: "blocked".to_string(),
                },
            );
        }
        let lines = file_fact_store_failure_summary(&stats);
        // Header, five rows, one remainder line naming the unlisted 35.
        assert_eq!(lines.len(), 7, "{lines:?}");
        assert!(lines[0].contains("40 repo file fact cache store failure(s)"));
        assert!(lines[1].contains("src/f0.rs [create_dir]: blocked"));
        assert!(lines[6].contains("and 35 more"));
        assert_eq!(file_fact_store_failure_rows(&stats).len(), 32);
        assert_eq!(stats.store_failures_dropped, 8);
    }

    #[cfg(unix)]
    #[test]
    fn cache_receipt_names_non_utf8_failure_paths_as_unrepresentable() {
        use std::ffi::OsStr;
        use std::os::unix::ffi::OsStrExt;
        let mut stats = FileFactCacheStats::zero_work();
        stats.record_store_failure(
            Path::new("src").join(OsStr::from_bytes(b"bad\xff.rs")),
            super::super::seam_cache::FileFactStoreError {
                stage: super::super::seam_cache::FileFactStoreStage::Write,
                message: "lossy failure".to_string(),
            },
        );
        let value = file_fact_cache_receipt(&stats);
        assert_eq!(value["store_errors"], 1);
        assert_eq!(value["store_failures"][0]["path"], serde_json::Value::Null);
    }

    #[test]
    fn only_custom_harness_targets_receive_file_wide_evidence_role() -> Result<(), String> {
        // #3532 review: a registered attribute applies to individual
        // functions, so its target must not enter the file-wide harness
        // evidence set — a mixed production file keeps seeding seams.
        // #3608: a custom_harness target additionally needs its
        // `harness = false` premise confirmed by the parsed Cargo target
        // metadata; an undeclared target keeps nothing.
        let config = crate::config::tests_only_parse(
            r#"[analysis]
[[analysis.test_harnesses]]
registration_id = "mimic"
target = "tests/mimic.rs"
kind = "custom_harness"
adapter = "libtest_mimic_v1"
marker = "libtest_mimic::Trial"

[[analysis.test_harnesses]]
registration_id = "contract"
target = "src/lib.rs"
kind = "registered_attribute"
adapter = "exact_attribute_v1"
marker = "myco::contract_test"

[[analysis.test_harnesses]]
registration_id = "misdeclared"
target = "src/misdeclared.rs"
kind = "custom_harness"
adapter = "libtest_mimic_v1"
marker = "libtest_mimic::Trial"
"#,
        )
        .map_err(|error| format!("fixture config parses: {error}"))?;
        let root = std::env::temp_dir().join(format!(
            "ripr-harness-role-{}",
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|duration| duration.as_nanos())
                .unwrap_or(0)
        ));
        std::fs::create_dir_all(root.join("src")).map_err(|error| error.to_string())?;
        // A name-only target reaches metadata's inventory only when its
        // conventional-layout file exists (#3634).
        std::fs::create_dir_all(root.join("tests")).map_err(|error| error.to_string())?;
        std::fs::write(root.join("tests/mimic.rs"), "").map_err(|error| error.to_string())?;
        std::fs::write(
            root.join("Cargo.toml"),
            "[package]\nname = 'role-fixture'\nversion = '0.1.0'\n\n[workspace]\n\n[[test]]\nname = 'mimic'\nharness = false\n",
        )
        .map_err(|error| error.to_string())?;
        let targets = harness_targets_from_config(&root, &config);
        assert_eq!(
            targets,
            std::iter::once(PathBuf::from("tests/mimic.rs"))
                .collect::<std::collections::BTreeSet<_>>(),
            "the declared harness = false target keeps the grant; the attribute \
             target never has it and the undeclared custom target loses it"
        );
        let _ = std::fs::remove_dir_all(&root);
        Ok(())
    }
    use crate::analysis::rust_index::{
        FileFacts, FunctionFact, RaRustSyntaxAdapter, RustSyntaxAdapter,
    };
    use crate::analysis::seam_cache::files_content_hash;
    use crate::domain::SymbolId;

    fn index_from_files(files: &[(PathBuf, &str)]) -> Result<RustIndex, String> {
        let adapter = RaRustSyntaxAdapter;
        let mut index = RustIndex::default();
        for (path, source) in files {
            let facts = adapter.summarize_file(path, source)?;
            // This fixture intentionally populates only the flat functions;
            // callers select flat tests separately from the per-file facts.
            let functions = facts.functions.clone();
            index.insert_file_only(path.clone(), facts);
            index.extend_functions(functions);
        }
        Ok(index)
    }

    #[test]
    fn shared_line_shapes_keep_exact_owners_in_full_and_bounded_inventory() -> Result<(), String> {
        let path = PathBuf::from("src/lib.rs");
        for (source, line) in [
            (
                include_str!("../../tests/data/repo-shared-line/opening.rs"),
                1,
            ),
            (
                include_str!("../../tests/data/repo-shared-line/closing.rs"),
                2,
            ),
            (
                include_str!("../../tests/data/repo-shared-line/production-before-test.rs"),
                1,
            ),
            (
                include_str!("../../tests/data/repo-shared-line/production-after-test.rs"),
                1,
            ),
            (
                include_str!("../../tests/data/repo-shared-line/nested-helper.rs"),
                1,
            ),
        ] {
            for boundary in [9, 10] {
                let source = source.replace("n > 10", &format!("n > {boundary}"));
                let index = index_from_files(&[(path.clone(), &source)])?;
                let full = inventory_seams_from_index_checked(std::slice::from_ref(&path), &index)?;
                let bounded = inventory_seams_from_index_bounded(
                    std::slice::from_ref(&path),
                    &index,
                    Some(20),
                )?;
                assert_eq!(full, bounded.seams);
                assert_eq!(
                    full.len(),
                    1,
                    "test-only shape or missing production: {source}"
                );
                let seam = &full[0];
                assert_eq!(seam.owner(), "src/lib.rs::price");
                assert_eq!(seam.expression(), format!("n > {boundary}"));
                assert_eq!(seam.display_line(), line);
                assert_eq!(
                    seam.byte_offset(),
                    source
                        .find(&format!("n > {boundary}"))
                        .ok_or("missing source predicate")?
                );
            }
        }
        Ok(())
    }

    #[test]
    fn shared_line_field_admission_uses_the_exact_impl_owner() -> Result<(), String> {
        let source = include_str!("../../tests/data/repo-shared-line/field.rs");
        assert_eq!(
            written_field_seam_files(&[("src/counter.rs", source)])?,
            vec!["src/counter.rs"]
        );
        Ok(())
    }

    /// #7203: the production inventory's seam IDs must not move when the
    /// identical committed tree is checked out with CRLF working-tree
    /// line endings instead of LF.
    #[test]
    fn inventory_seam_ids_are_stable_across_crlf_and_lf_line_endings() -> Result<(), String> {
        // #7203: the same committed tree checked out with a CRLF working
        // tree (`core.autocrlf=true`) must yield the same seam IDs as the
        // LF spelling. `ripr outcome` joins snapshots by seam ID, so a
        // byte-spelling shift reported a real test improvement as
        // new+removed instead of closed (RIPR-SPEC-0005 § Stable Seam ID
        // Rules: IDs must be stable across runs of the same logical code).
        let lf = concat!(
            "pub fn discounted_total(amount_cents: i64, discount_threshold_cents: i64) -> i64 {\n",
            "    if amount_cents >= discount_threshold_cents {\n",
            "        amount_cents - discount_threshold_cents\n",
            "    } else {\n",
            "        amount_cents\n",
            "    }\n",
            "}\n",
        );
        let crlf = lf.replace('\n', "\r\n");
        let path = PathBuf::from("src/main.rs");
        let lf_seams = inventory_seams_from_index(
            std::slice::from_ref(&path),
            &index_from_files(&[(path.clone(), lf)])?,
        );
        let crlf_seams = inventory_seams_from_index(
            std::slice::from_ref(&path),
            &index_from_files(&[(path.clone(), crlf.as_str())])?,
        );
        // The fixture must actually carry seams on both sides before the
        // identity comparison can mean anything.
        if lf_seams.is_empty() || crlf_seams.is_empty() {
            return Err(format!(
                "expected seams in both spellings, got lf={} crlf={}",
                lf_seams.len(),
                crlf_seams.len()
            ));
        }
        if lf_seams.len() != crlf_seams.len() {
            return Err(format!(
                "line-ending spelling must not change the seam set: lf={} crlf={}",
                lf_seams.len(),
                crlf_seams.len()
            ));
        }
        for (lf_seam, crlf_seam) in lf_seams.iter().zip(crlf_seams.iter()) {
            if lf_seam.owner() != crlf_seam.owner()
                || lf_seam.kind() != crlf_seam.kind()
                || lf_seam.expression() != crlf_seam.expression()
            {
                return Err(format!(
                    "spellings must pair the same logical seam: {:?} vs {:?}",
                    (lf_seam.owner(), lf_seam.kind(), lf_seam.expression()),
                    (crlf_seam.owner(), crlf_seam.kind(), crlf_seam.expression()),
                ));
            }
            // Control that the fixture exercises the bug: the raw byte
            // offsets genuinely shift with the spelling (the predicate sits
            // behind line 1's terminator).
            if lf_seam.byte_offset() >= crlf_seam.byte_offset() {
                return Err(format!(
                    "expected the CRLF spelling to shift the raw offset: lf={} crlf={}",
                    lf_seam.byte_offset(),
                    crlf_seam.byte_offset()
                ));
            }
            if lf_seam.id() != crlf_seam.id() {
                return Err(format!(
                    "identical logical seam changed ID with line-ending spelling: \
                     lf {} ({}) at byte {} vs crlf {} ({}) at byte {}",
                    lf_seam.id().as_str(),
                    lf_seam.owner(),
                    lf_seam.byte_offset(),
                    crlf_seam.id().as_str(),
                    crlf_seam.owner(),
                    crlf_seam.byte_offset(),
                ));
            }
        }
        Ok(())
    }

    /// #5357: the production inventory reads the owner's parser facts into
    /// the seam's call shape. Before the fix every seam rendered
    /// `name(..)`, so a `&self` method was suggested as a free call.
    #[test]
    fn inventory_seams_carry_owner_call_shape_from_parser_facts() -> Result<(), String> {
        let source = concat!(
            "pub fn clamp_units(units: u64) -> u64 { if units > 10 { 10 } else { units } }\n",
            "pub struct ByteSize(pub u64);\n",
            "impl ByteSize {\n",
            "    pub fn as_whole_units(&self, unit: u64) -> u64 { if unit == 0 { 0 } else { self.0 / unit } }\n",
            "    pub fn from_kib(kib: u64) -> u64 { if kib > 4 { kib * 1024 } else { 0 } }\n",
            "    pub fn outer(&self) -> bool {\n",
            "        fn local(n: u64) -> bool { n > 3 }\n",
            "        local(self.0)\n",
            "    }\n",
            "}\n",
            "pub trait Units {\n",
            "    fn units(&self) -> u64 { if self.raw() > 1 { 1 } else { 0 } }\n",
            "    fn raw(&self) -> u64;\n",
            "}\n",
            "impl Units for ByteSize { fn raw(&self) -> u64 { if self.0 > 7 { 7 } else { self.0 } } }\n",
            "impl<T: Copy> Units for &T { fn raw(&self) -> u64 { if 2 > 1 { 2 } else { 3 } } }\n",
        );
        let path = PathBuf::from("src/lib.rs");
        let index = index_from_files(&[(path.clone(), source)])?;
        let seams = inventory_seams_from_index(std::slice::from_ref(&path), &index);
        let shape_of = |owner_suffix: &str, expression: &str| {
            seams
                .iter()
                .find(|seam| {
                    seam.owner().ends_with(owner_suffix) && seam.expression().contains(expression)
                })
                .map(|seam| seam.owner_call().clone())
        };
        let method = |self_type: &str| {
            Some(OwnerCallShape::Method {
                self_type: self_type.to_string(),
            })
        };
        assert_eq!(
            shape_of("::clamp_units", "units > 10"),
            Some(OwnerCallShape::Free)
        );
        assert_eq!(
            shape_of("::as_whole_units", "unit == 0"),
            method("ByteSize")
        );
        assert_eq!(
            shape_of("::from_kib", "kib > 4"),
            Some(OwnerCallShape::Associated {
                self_type: "ByteSize".to_string()
            })
        );
        // A function-local `fn` is not nameable from a test.
        assert_eq!(shape_of("::local", "n > 3"), Some(OwnerCallShape::Unknown));
        // A trait default method has no concrete receiver type.
        assert_eq!(
            shape_of("::units", "self.raw() > 1"),
            Some(OwnerCallShape::Unknown)
        );
        // A trait impl for a named type is called with method syntax.
        assert_eq!(shape_of("::raw", "self.0 > 7"), method("ByteSize"));
        // A blanket impl's self type is not a plain named path.
        assert_eq!(shape_of("::raw", "2 > 1"), Some(OwnerCallShape::Unknown));
        Ok(())
    }

    /// #12061: the production inventory records whether a field write's owner
    /// borrows its receiver, and only for field writes, so the hover, packet
    /// and human step can word the read from one fact.
    #[test]
    fn inventory_field_write_seams_record_whether_the_owner_borrows_its_receiver()
    -> Result<(), String> {
        let source = concat!(
            "#[derive(Clone, Copy)]\n",
            "pub struct Opts { pub retries: u32 }\n",
            "impl Opts {\n",
            "    pub fn bump(&mut self) { self.retries += 2; }\n",
            "    pub fn with_retries(mut self, n: u32) -> Self {\n",
            "        self.retries = n * 2;\n",
            "        self\n",
            "    }\n",
            "    pub fn big(&self) -> bool { self.retries > 7 }\n",
            "}\n",
        );
        let path = PathBuf::from("src/lib.rs");
        let index = index_from_files(&[(path.clone(), source)])?;
        let seams = inventory_seams_from_index(std::slice::from_ref(&path), &index);
        let fact = |owner_suffix: &str, expression: &str| {
            seams
                .iter()
                .find(|seam| {
                    seam.owner().ends_with(owner_suffix) && seam.expression().contains(expression)
                })
                .map(|seam| seam.owner_borrows_receiver())
        };
        assert_eq!(fact("::bump", "self.retries += 2"), Some(Some(true)));
        assert_eq!(
            fact("::with_retries", "self.retries = n * 2"),
            Some(Some(false))
        );
        // Not a field write: nothing recorded.
        assert_eq!(fact("::big", "self.retries > 7"), Some(None));
        Ok(())
    }

    /// Seam id, class and the full evidence payload, so a stage that
    /// changed any rendered evidence (related tests, stages, values)
    /// shows up, not only a changed class.
    fn class_by_id(classified: &[ClassifiedSeam]) -> Vec<(String, &'static str, String)> {
        classified
            .iter()
            .map(|entry| {
                (
                    entry.seam.id().as_str().to_string(),
                    entry.class.as_str(),
                    serde_json::to_string(&entry.evidence).unwrap_or_default(),
                )
            })
            .collect()
    }

    #[test]
    fn streamed_review_releases_raw_source_before_evidence_on_cold_and_warm_cache()
    -> Result<(), String> {
        // The cold and warm passes must share one effective seam limit: a
        // concurrent pilot or repair test moving the cap would key the two
        // passes differently and break the warm comparison (#12421).
        let _seam_limit_mutators = hold_seam_limit_mutators();
        struct Consumer(Vec<(usize, ClassifiedSeam)>);
        impl ScopedEvidenceConsumer for Consumer {
            fn in_first_stage(&self, _: &RepoSeam) -> bool {
                true
            }
            fn observe(&mut self, ordinal: usize, entry: ClassifiedSeam) -> Result<(), String> {
                self.0.push((ordinal, entry));
                Ok(())
            }
            fn first_stage_sufficient(&self) -> bool {
                false
            }
            fn retained_payloads(&self) -> usize {
                self.0.len()
            }
        }
        let root = make_tempdir("review-source-lifetime")?;
        let padding = "x".repeat(2 * 1024 * 1024);
        write_file(
            &root.join("src/lib.rs"),
            &format!("/*{padding}*/\npub fn eligible(n: i32) -> bool {{ n >= 10 }}\n"),
        )?;
        write_file(
            &root.join("tests/boundary.rs"),
            "#[test] fn boundary() { assert!(eligible(10)); assert!(!eligible(9)); }",
        )?;
        let mut previous = None;
        let mut lifetime_runs = Vec::new();
        for warm in [false, true] {
            let (_guard, counts) = source_lifetime_probe::Guard::install(&root);
            let mut sink = Consumer(Vec::new());
            let inventory = inventory_diff_scoped_streamed_seams_at_with_config(
                &root,
                &RiprConfig::default(),
                &[PathBuf::from("src/lib.rs")],
                &["eligible".into()],
                &mut sink,
            )?;
            let counts = counts
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            lifetime_runs.push(counts.clone());
            assert!(!sink.0.is_empty());
            assert!(
                sink.0
                    .iter()
                    .any(|(_, entry)| !entry.evidence.related_tests.is_empty())
            );
            assert_eq!(inventory.classified_seams_considered, sink.0.len());
            assert_eq!(inventory.unevaluated_seams, 0);
            assert_eq!(inventory.total_production_files, 1);
            assert_eq!(
                inventory.scoped_production_files,
                [PathBuf::from("src/lib.rs")]
            );
            assert_eq!(
                inventory.changed_production_files,
                [PathBuf::from("src/lib.rs")]
            );
            assert!(inventory.immediate_caller_files.is_empty());
            assert!(inventory.absent_changed_files.is_empty());
            assert_eq!(inventory.total_rust_files, 2);
            assert_eq!(inventory.file_fact_cache.corrupt_ignored, 0);
            assert_eq!(inventory.file_fact_cache.store_errors, 0);
            assert_eq!(inventory.file_fact_cache.hits, if warm { 2 } else { 0 });
            assert_eq!(inventory.file_fact_cache.misses, if warm { 0 } else { 2 });
            let behavior = (
                inventory.workspace_cache_key,
                serde_json::to_string(&sink.0).map_err(|err| err.to_string())?,
                inventory.classified_seams_considered,
                inventory.unevaluated_seams,
                inventory.total_production_files,
                inventory.scoped_production_files,
                inventory.changed_production_files,
                inventory.immediate_caller_files,
                inventory.absent_changed_files,
            );
            if let Some(expected) = previous.as_ref() {
                assert_eq!(&behavior, expected);
            }
            previous = Some(behavior);
        }
        for counts in lifetime_runs {
            assert_eq!(counts.constructed, 1);
            assert_eq!(counts.destroyed, 1);
            assert!(counts.source_bytes > 2 * 1024 * 1024);
            assert!(
                !counts.evidence_boundaries.is_empty(),
                "real evidence authority must run"
            );
            assert!(
                counts.evidence_boundaries.iter().all(|bytes| *bytes == 0),
                "raw source remains live at evidence construction: {:?}",
                counts.evidence_boundaries
            );
        }
        std::fs::remove_dir_all(&root).map_err(|err| err.to_string())?;
        Ok(())
    }

    #[test]
    fn streamed_windows_preserve_full_evidence_and_refuse_boundary_cancellation()
    -> Result<(), String> {
        use crate::analysis::cancellation::{
            AnalysisAbortKind, AnalysisCancellationToken, with_token,
        };
        struct Consumer {
            entries: Vec<ClassifiedSeam>,
            cancel: Option<AnalysisCancellationToken>,
            sufficient: bool,
        }
        impl ScopedEvidenceConsumer for Consumer {
            fn in_first_stage(&self, seam: &RepoSeam) -> bool {
                seam.owner().ends_with("eligible")
            }
            fn observe(&mut self, _: usize, entry: ClassifiedSeam) -> Result<(), String> {
                self.entries.push(entry);
                if let Some(token) = &self.cancel {
                    token.cancel(AnalysisAbortKind::Cancelled);
                }
                Ok(())
            }
            fn first_stage_sufficient(&self) -> bool {
                self.sufficient
            }
            fn retained_payloads(&self) -> usize {
                self.entries.len()
            }
        }
        let path = PathBuf::from("src/lib.rs");
        let source =
            "pub fn eligible(n:i32)->bool { n >= 10 }\npub fn other(n:i32)->bool { n < 20 }";
        let mut index = index_from_files(&[
            (path.clone(), source),
            (
                PathBuf::from("tests/boundary.rs"),
                "#[test] fn exercises_both() { let _ = eligible(11); let _ = other(11); }",
            ),
        ])?;
        let tests = index
            .files()
            .values()
            .flat_map(|facts| facts.tests.iter().cloned())
            .collect::<Vec<_>>();
        index.replace_tests(tests);
        assert!(!index.tests().is_empty());
        let seams = inventory_seams_from_index(&[path], &index);
        if seams.len() < 2 {
            return Err("fixture must span windows".into());
        }
        let (expected, _, _) = classify_scoped_seams(seams.clone(), &index, None)?;
        for owner in ["eligible", "other"] {
            assert!(
                expected
                    .iter()
                    .any(|entry| entry.seam.owner().ends_with(owner)
                        && !entry.evidence.related_tests.is_empty()),
                "shared test evidence must reach {owner}"
            );
        }
        for width in [1, 2, 32] {
            let mut sink = Consumer {
                entries: Vec::new(),
                cancel: None,
                sufficient: false,
            };
            let (evaluated, skipped, limitations) =
                classify_scoped_seams_streamed(&seams, &index, &mut sink, width)?;
            assert_eq!((evaluated, skipped), (seams.len(), 0));
            assert!(limitations.is_empty(), "a healthy pass carries none");
            assert_eq!(class_by_id(&sink.entries), class_by_id(&expected));
        }
        let mut early = Consumer {
            entries: Vec::new(),
            cancel: None,
            sufficient: true,
        };
        let (evaluated, skipped, _) =
            classify_scoped_seams_streamed(&seams, &index, &mut early, 1)?;
        let first = expected
            .iter()
            .filter(|entry| entry.seam.owner().ends_with("eligible"))
            .cloned()
            .collect::<Vec<_>>();
        assert!(!first.is_empty());
        assert!(first.len() < seams.len());
        assert_eq!(
            (evaluated, skipped),
            (first.len(), seams.len() - first.len())
        );
        assert_eq!(class_by_id(&early.entries), class_by_id(&first));
        let token = AnalysisCancellationToken::new();
        let mut sink = Consumer {
            entries: Vec::new(),
            cancel: Some(token.clone()),
            sufficient: false,
        };
        let result = with_token(&token, || {
            classify_scoped_seams_streamed(&seams, &index, &mut sink, 1)
        });
        assert_eq!(
            result.err().as_deref(),
            Some("analysis cancelled: Cancelled")
        );
        assert_eq!(sink.entries.len(), 1, "second window must not begin");
        Ok(())
    }

    #[test]
    fn staged_scope_evidence_skips_the_rest_only_when_the_first_stage_is_sufficient()
    -> Result<(), String> {
        let prod = PathBuf::from("src/pricing.rs");
        let prod_source = r#"
pub fn discounted_total(amount: i32, threshold: i32) -> i32 {
    if amount >= threshold { amount - 10 } else { amount }
}

pub fn taxed_total(amount: i32) -> i32 {
    if amount > 100 { amount + 5 } else { amount }
}
"#;
        let test_path = PathBuf::from("tests/pricing.rs");
        let test_source = r#"
#[test]
fn discounted_total_applies_at_threshold() {
    assert_eq!(discounted_total(100, 100), 90);
}

#[test]
fn taxed_total_runs() {
    let _ = taxed_total(200);
}
"#;
        let index = index_from_files(&[(prod.clone(), prod_source), (test_path, test_source)])?;
        let seams = inventory_seams_from_index(&[prod], &index);
        let (unstaged, unstaged_skipped, _) = classify_scoped_seams(seams.clone(), &index, None)?;
        let first = |seam: &RepoSeam| seam.owner().ends_with("discounted_total");
        let first_ids = unstaged
            .iter()
            .filter(|entry| first(&entry.seam))
            .cloned()
            .collect::<Vec<_>>();
        let first_ids = class_by_id(&first_ids);
        if first_ids.iter().any(|(_, _, evidence)| evidence.is_empty()) {
            return Err("evidence must serialize".to_string());
        }
        if unstaged_skipped != 0 || first_ids.is_empty() || first_ids.len() == unstaged.len() {
            return Err(format!(
                "fixture must split into both stages: {} of {} seams first, {unstaged_skipped} skipped",
                first_ids.len(),
                unstaged.len()
            ));
        }

        let offered = std::cell::Cell::new(0);
        let accept = |classified: &[ClassifiedSeam]| {
            offered.set(classified.len());
            true
        };
        let (staged, skipped, _) = classify_scoped_seams(
            seams.clone(),
            &index,
            Some(&DiffScopeEvidenceStages {
                first: &first,
                sufficient: &accept,
                reuse: None,
            }),
        )?;
        assert_eq!(offered.get(), first_ids.len());
        assert_eq!(class_by_id(&staged), first_ids);
        assert_eq!(skipped, unstaged.len() - first_ids.len());

        let decline = |_: &[ClassifiedSeam]| false;
        let (declined, declined_skipped, _) = classify_scoped_seams(
            seams,
            &index,
            Some(&DiffScopeEvidenceStages {
                first: &first,
                sufficient: &decline,
                reuse: None,
            }),
        )?;
        assert_eq!(declined_skipped, 0);
        assert_eq!(class_by_id(&declined), class_by_id(&unstaged));
        Ok(())
    }

    #[test]
    fn scoped_evidence_rejects_deadline_after_the_final_seam() -> Result<(), String> {
        use crate::analysis::cancellation::{AnalysisCancellationToken, AnalysisClock, with_token};
        use std::sync::{
            Arc,
            atomic::{AtomicUsize, Ordering},
        };
        let path = PathBuf::from("src/lib.rs");
        let mut index = index_from_files(&[(
            path.clone(),
            r#"
pub fn eligible(value: i32) -> bool { if value >= 10 { true } else { false } }
#[cfg(test)] mod tests {
    #[test] fn equality() { assert_eq!(super::eligible(10), true); }
}
"#,
        )])?;
        let tests = index
            .files()
            .values()
            .flat_map(|facts| facts.tests.iter().cloned())
            .collect::<Vec<_>>();
        index.replace_tests(tests);
        let seams = inventory_seams_from_index(&[path], &index);
        if seams.is_empty() || index.tests().is_empty() {
            return Err(
                "late deadline fixture must contain production seams and a test".to_string(),
            );
        }
        let started = Instant::now();
        let observations = Arc::new(AtomicUsize::new(0));
        let clock_observations = Arc::clone(&observations);
        let clock: AnalysisClock = Arc::new(move || {
            clock_observations.fetch_add(1, Ordering::SeqCst);
            started
        });
        let token = AnalysisCancellationToken::with_budget(started, Duration::from_secs(1), clock);
        let complete = with_token(&token, || {
            test_grip_evidence::evidence_for_seams(&seams, &index)
        });
        if complete.len() != seams.len() {
            return Err("unexpired evidence must cover every selected seam".to_string());
        }
        let last_evidence_observation = observations.load(Ordering::SeqCst);
        if last_evidence_observation <= seams.len() {
            return Err("fixture did not enter evidence context construction".to_string());
        }
        let expected = serde_json::to_value(classify_complete_scoped_evidence(
            seams.clone(),
            complete.clone(),
        )?)
        .map_err(|error| format!("serialize complete baseline: {error}"))?;
        let clock_calls = Arc::new(AtomicUsize::new(0));
        let owned_calls = Arc::clone(&clock_calls);
        let deadline = AnalysisCancellationToken::with_budget(
            started,
            Duration::from_secs(1),
            Arc::new(move || {
                let call = owned_calls.fetch_add(1, Ordering::SeqCst);
                if call >= last_evidence_observation {
                    started + Duration::from_secs(1)
                } else {
                    started
                }
            }),
        );
        let result = with_token(&deadline, || {
            let evidence = test_grip_evidence::evidence_for_seams(&seams, &index);
            if clock_calls.load(Ordering::SeqCst) != last_evidence_observation
                || serde_json::to_value(&evidence).map_err(|error| error.to_string())?
                    != serde_json::to_value(&complete).map_err(|error| error.to_string())?
            {
                return Err("deadline fixture expired before the final evidence result".to_string());
            }
            classify_complete_scoped_evidence(seams.clone(), evidence)
        });
        if !result.is_err_and(|error| error.contains("DeadlineExceeded"))
            || deadline.abort_kind() != Some(cancellation::AnalysisAbortKind::DeadlineExceeded)
        {
            return Err("final evidence deadline was classified as complete".to_string());
        }
        // Deadline-free consumers retain identical seam identities/evidence.
        let actual = serde_json::to_value(classify_complete_scoped_evidence(seams, complete)?)
            .map_err(|error| format!("serialize deadline-free evidence: {error}"))?;
        if actual != expected {
            return Err("deadline-free classification changed canonical evidence".to_string());
        }
        Ok(())
    }

    #[test]
    fn given_production_predicate_shape_when_repo_inventory_runs_then_predicate_boundary_seam_is_emitted()
    -> Result<(), String> {
        let path = PathBuf::from("src/pricing.rs");
        let source = r#"
pub fn discounted_total(amount: i32, threshold: i32) -> i32 {
    if amount >= threshold { amount - 10 } else { amount }
}
"#;
        let index = index_from_files(&[(path.clone(), source)])?;
        let seams = inventory_seams_from_index(&[path], &index);

        if !seams
            .iter()
            .any(|s| s.kind() == SeamKind::PredicateBoundary)
        {
            return Err(format!(
                "expected at least one PredicateBoundary seam, got {:?}",
                seams.iter().map(|s| s.kind().as_str()).collect::<Vec<_>>()
            ));
        }
        let predicate_seam = seams
            .iter()
            .find(|s| s.kind() == SeamKind::PredicateBoundary)
            .ok_or_else(|| "missing predicate seam".to_string())?;
        if !predicate_seam.owner().contains("discounted_total") {
            return Err(format!(
                "predicate seam owner should contain discounted_total, got {}",
                predicate_seam.owner()
            ));
        }
        Ok(())
    }

    #[test]
    fn given_match_and_predicate_shapes_when_repo_inventory_runs_then_arms_have_full_spans()
    -> Result<(), String> {
        // `match` remains a token-only shape; actual arms get full geometry
        // without moving their token anchors or changing their identity.
        let path = PathBuf::from("src/classify.rs");
        let source = r#"pub fn classify(n: i32) -> &'static str {
    if n >= 0 { "nonneg" } else { "neg" }
}
pub fn name(n: i32) -> &'static str {
    match n {
        0 => "zero",
        _ => "other",
    }
}
"#;
        let index = index_from_files(&[(path.clone(), source)])?;
        let seams = inventory_seams_from_index(&[path], &index);
        let predicate = seams
            .iter()
            .find(|s| s.kind() == SeamKind::PredicateBoundary)
            .ok_or_else(|| "missing predicate seam".to_string())?;
        let span = predicate
            .span()
            .ok_or_else(|| "predicate seam must carry a span".to_string())?;
        assert_eq!((span.start_line, span.start_column), (2, 8));
        assert_eq!((span.end_line, span.end_column), (2, 14));
        for seam in seams.iter().filter(|s| s.kind() == SeamKind::MatchArm) {
            assert_eq!(
                seam.span().is_some(),
                !seam.expression().starts_with("match ")
            );
        }
        if !seams.iter().any(|s| s.kind() == SeamKind::MatchArm) {
            return Err("expected at least one match-arm seam".to_string());
        }
        Ok(())
    }

    #[test]
    fn given_test_file_predicate_shape_when_repo_inventory_runs_then_no_production_seam_is_emitted()
    -> Result<(), String> {
        let prod = PathBuf::from("src/lib.rs");
        let prod_source = "pub fn dummy() {}\n";
        let test_path = PathBuf::from("tests/some_test.rs");
        let test_source = r#"
#[test]
fn predicate_inside_test() {
    let x = 5;
    if x >= 3 {
        assert!(true);
    }
}
"#;
        let index = index_from_files(&[
            (prod.clone(), prod_source),
            (test_path.clone(), test_source),
        ])?;
        // Caller filters production files exactly the way the role model
        // does: evidence role never enters the production set.
        let context = workspace::SourceRoleContext::empty();
        let production_files: Vec<PathBuf> = [prod, test_path.clone()]
            .into_iter()
            .filter(|p| workspace::classify_with(p, &context).seeds_production_findings())
            .collect();

        if production_files.iter().any(|p| p == &test_path) {
            return Err("test file should not be in production_files".to_string());
        }

        let seams = inventory_seams_from_index(&production_files, &index);
        for seam in &seams {
            let path_str = seam.file().to_string_lossy();
            if path_str.contains("tests/") || path_str.contains("tests\\") {
                return Err(format!(
                    "seam emitted from a test file: {} (kind {})",
                    path_str,
                    seam.kind().as_str()
                ));
            }
        }
        Ok(())
    }

    #[test]
    fn given_same_files_in_different_walk_order_when_repo_inventory_runs_then_seam_ids_are_stable()
    -> Result<(), String> {
        let a = PathBuf::from("src/a.rs");
        let a_src = r#"
pub fn check_a(x: i32) -> bool {
    x > 5
}
"#;
        let b = PathBuf::from("src/b.rs");
        let b_src = r#"
pub fn check_b(x: i32) -> i32 {
    if x < 0 { return -1; }
    x
}
"#;
        let mut index = index_from_files(&[(a.clone(), a_src), (b.clone(), b_src)])?;

        let forward = inventory_seams_from_index(&[a.clone(), b.clone()], &index);
        let reversed = inventory_seams_from_index(&[b.clone(), a.clone()], &index);

        let forward_ids: Vec<&str> = forward.iter().map(|s| s.id().as_str()).collect();
        let reversed_ids: Vec<&str> = reversed.iter().map(|s| s.id().as_str()).collect();
        if forward_ids != reversed_ids {
            return Err(format!(
                "seam IDs depend on input order:\n  forward:  {forward_ids:?}\n  reversed: {reversed_ids:?}"
            ));
        }
        assert!(!forward_ids.is_empty());
        let facts = index.file_data_mut(&a).ok_or("fixture file facts")?;
        let probe = facts
            .probe_shapes
            .first()
            .ok_or("fixture predicate")?
            .clone();
        facts.probe_shapes.push(probe);
        let repeated = inventory_seams_from_index(&[b.clone(), a.clone(), b, a], &index);
        assert_eq!(
            repeated
                .iter()
                .map(|seam| seam.id().as_str())
                .collect::<Vec<_>>(),
            forward_ids
        );
        Ok(())
    }

    #[test]
    fn given_error_path_shape_when_repo_inventory_runs_then_error_variant_seam_is_emitted()
    -> Result<(), String> {
        let path = PathBuf::from("src/parse.rs");
        let source = r#"
pub fn parse(value: &str) -> Result<i32, String> {
    if value.is_empty() {
        return Err("empty input".to_string());
    }
    value
        .parse::<i32>()
        .map_err(|err| format!("parse failed: {err}"))
}
"#;
        let index = index_from_files(&[(path.clone(), source)])?;
        let seams = inventory_seams_from_index(&[path], &index);

        if !seams.iter().any(|s| s.kind() == SeamKind::ErrorVariant) {
            return Err(format!(
                "expected at least one ErrorVariant seam, got {:?}",
                seams.iter().map(|s| s.kind().as_str()).collect::<Vec<_>>()
            ));
        }
        Ok(())
    }

    #[test]
    fn error_variant_discriminator_stores_exact_variant_identity() {
        assert_eq!(
            required_discriminator_for(
                SeamKind::ErrorVariant,
                "return Err(AuthError::RevokedToken);",
            ),
            RequiredDiscriminator::ErrorVariant {
                variant: "AuthError::RevokedToken".to_string(),
            }
        );
    }

    #[test]
    fn ok_or_question_mark_discriminator_stores_the_returned_variant_identity() -> Result<(), String>
    {
        // #6695: production builds ErrorPath seams from `return` and tail
        // expressions (syntax/ra.rs); an `ok_or(Type::Variant)?` in either
        // position is recognised there and stores that variant through the
        // shared identity owner, so a sibling pin cannot match it in repo
        // mode. The short `E::Bad` has no `Error::` text to trip the older
        // shape triggers.
        let path = PathBuf::from("src/code.rs");
        let source = r#"
pub enum E {
    Bad,
    Other,
}

pub fn first_code(slot: Option<Result<u32, E>>) -> Result<u32, E> {
    return slot.ok_or(E::Bad)?;
}

pub fn last_code(slot: Option<Result<u32, E>>) -> Result<u32, E> {
    slot.ok_or_else(|| E::Bad)?
}
"#;
        let index = index_from_files(&[(path.clone(), source)])?;
        let seams = inventory_seams_from_index(&[path], &index);
        let ok_or_seams: Vec<_> = seams
            .iter()
            .filter(|seam| {
                seam.kind() == SeamKind::ErrorVariant && seam.expression().contains(".ok_or")
            })
            .collect();
        if ok_or_seams.len() != 2 {
            return Err(format!(
                "expected the return and tail ok_or ErrorVariant seams, got {:?}",
                seams
                    .iter()
                    .map(|seam| format!("{}:{}", seam.kind().as_str(), seam.expression()))
                    .collect::<Vec<_>>()
            ));
        }
        for seam in ok_or_seams {
            assert_eq!(
                seam.required_discriminator(),
                &RequiredDiscriminator::ErrorVariant {
                    variant: "E::Bad".to_string(),
                },
                "{}",
                seam.expression()
            );
        }
        // A closure-local `?` names no owner-level variant: the text stays
        // opaque and downstream variant checks stay fail-closed.
        let closure = "return |c| digit(c).ok_or(CodeError::NotDigit)?";
        assert_eq!(
            required_discriminator_for(SeamKind::ErrorVariant, closure),
            RequiredDiscriminator::ErrorVariant {
                variant: closure.to_string(),
            }
        );
        Ok(())
    }

    #[test]
    fn unparseable_error_variant_discriminator_stays_fail_closed() {
        let expression = "return Err(format!(\"failed: {reason}\"));";
        assert_eq!(
            required_discriminator_for(SeamKind::ErrorVariant, expression),
            RequiredDiscriminator::ErrorVariant {
                variant: expression.to_string(),
            }
        );
    }

    #[test]
    fn given_field_construction_shape_when_repo_inventory_runs_then_field_construction_seam_is_emitted()
    -> Result<(), String> {
        let path = PathBuf::from("src/build.rs");
        let source = r#"
pub struct Quote {
    pub amount: i32,
    pub fee: i32,
}

pub fn build_quote(amount: i32, fee: i32) -> Quote {
    Quote {
        amount: amount,
        fee: fee,
    }
}
"#;
        let index = index_from_files(&[(path.clone(), source)])?;
        let seams = inventory_seams_from_index(&[path], &index);

        if !seams
            .iter()
            .any(|s| s.kind() == SeamKind::FieldConstruction)
        {
            return Err(format!(
                "expected at least one FieldConstruction seam, got {:?}",
                seams.iter().map(|s| s.kind().as_str()).collect::<Vec<_>>()
            ));
        }
        Ok(())
    }

    /// The field a repository seam requires checked for each `self.` write in
    /// `source`, in source order.
    fn written_field_seams(source: &str) -> Result<Vec<(String, String)>, String> {
        let path = PathBuf::from("src/counter.rs");
        let index = index_from_files(&[(path.clone(), source)])?;
        let seams = inventory_seams_from_index(&[path], &index);
        Ok(seams
            .iter()
            .filter(|seam| seam.expression().starts_with("self."))
            .filter_map(|seam| match seam.required_discriminator() {
                RequiredDiscriminator::FieldValue { field }
                    if seam.kind() == SeamKind::FieldConstruction =>
                {
                    Some((seam.expression().to_string(), field.clone()))
                }
                _ => None,
            })
            .collect())
    }

    /// The `self.` write seams of `files` (every file production), by owner
    /// file, over one shared index.
    fn written_field_seam_files(files: &[(&str, &str)]) -> Result<Vec<String>, String> {
        let owned: Vec<(PathBuf, &str)> = files
            .iter()
            .map(|(path, source)| (PathBuf::from(path), *source))
            .collect();
        let mut index = index_from_files(&owned)?;
        let adapter = RaRustSyntaxAdapter;
        for (path, source) in &owned {
            index.extend_tests(adapter.summarize_file(path, source)?.tests.iter().cloned());
        }
        let paths: Vec<PathBuf> = owned.iter().map(|(path, _)| path.clone()).collect();
        let full = inventory_seams_from_index(&paths, &index);
        let bounded = inventory_seams_from_index_bounded(&paths, &index, None)?;
        let mut streamed = Vec::new();
        visit_inventory_seams(&paths, &index, |seam| {
            streamed.push(seam);
            Ok(())
        })?;
        let keys = |seams: &[RepoSeam]| -> std::collections::BTreeSet<_> {
            seams.iter().map(SeamSortKey::of).collect()
        };
        assert_eq!(keys(&full), keys(&bounded.seams), "bounded field admission");
        assert_eq!(
            keys(&full),
            keys(&streamed),
            "compact-prefill visitor field admission"
        );
        Ok(full
            .iter()
            .filter(|seam| seam.expression().starts_with("self."))
            .map(|seam| seam.file().display().to_string().replace('\\', "/"))
            .collect())
    }

    /// #11870: a non-public field's write gets a seam only when its struct is
    /// declared in the owner's file and a test reads the field weakly.
    #[test]
    fn a_private_field_write_is_graded_only_when_declared_here_and_read_weakly()
    -> Result<(), String> {
        let tests = |read: &str| {
            format!(
                "\n#[cfg(test)]\nmod tests {{\n    use super::*;\n\n    #[test]\n    fn t() {{\n        let mut c = C::new();\n        c.bump();\n        {read}\n    }}\n}}\n"
            )
        };
        let declaration = "pub struct C {\n    count: u32,\n}\n";
        let imp = "impl C {\n    pub fn new() -> Self {\n        C { count: 0 }\n    }\n\n    pub fn bump(&mut self) {\n        self.count = 2;\n    }\n}\n";
        let here = format!("{declaration}{imp}{}", tests("assert!(c.count > 0);"));
        assert_eq!(
            written_field_seam_files(&[("src/counter.rs", &here)])?,
            vec!["src/counter.rs".to_string()]
        );
        // The struct is declared in another file: its visibility is unknown.
        let split = format!("{imp}{}", tests("assert!(c.count > 0);"));
        assert!(
            written_field_seam_files(&[("src/counter.rs", &split), ("src/types.rs", declaration)])?
                .is_empty()
        );
        // No test reads the field by name: a getter-observed write is no gap.
        let unread = format!("{declaration}{imp}{}", tests("assert!(c.is_set());"));
        assert!(written_field_seam_files(&[("src/counter.rs", &unread)])?.is_empty());
        // Two same-named structs make the declaration ambiguous.
        let twin =
            format!("mod other {{\n    pub struct C {{\n        count: u32,\n    }}\n}}\n{here}");
        assert!(written_field_seam_files(&[("src/counter.rs", &twin)])?.is_empty());
        Ok(())
    }

    /// Wave F2a: inventory hands the field admission's grip context to the
    /// evidence pass, and evidence over the shared context matches a fresh one.
    #[test]
    fn inventory_hands_admission_context_to_the_evidence_pass() -> Result<(), String> {
        let source = "pub struct C {\n    count: u32,\n}\n\nimpl C {\n    pub fn new() -> Self {\n        C { count: 0 }\n    }\n\n    pub fn bump(&mut self) {\n        self.count = 2;\n    }\n}\n\n#[cfg(test)]\nmod tests {\n    use super::*;\n\n    #[test]\n    fn t() {\n        let mut c = C::new();\n        c.bump();\n        assert!(c.count > 0);\n    }\n}\n";
        let path = PathBuf::from("src/counter.rs");
        let mut index = index_from_files(&[(path.clone(), source)])?;
        let adapter = RaRustSyntaxAdapter;
        index.extend_tests(adapter.summarize_file(&path, source)?.tests.iter().cloned());
        let (seams, shared_context) =
            inventory_seams_from_index_checked_with_context(&[path], &index)?;
        assert!(!seams.is_empty(), "the weakly read field write is admitted");
        let shared_context =
            shared_context.ok_or("field admission builds its grip context on first need")?;
        let (shared_evidence, shared_limitations) =
            test_grip_evidence::evidence_for_seams_reporting_failure_with_shared_context(
                &seams,
                &index,
                Some(shared_context),
            )?;
        let (fresh_evidence, fresh_limitations) =
            test_grip_evidence::evidence_for_seams_reporting_failure_with_shared_context(
                &seams, &index, None,
            )?;
        assert_eq!(
            format!("{shared_evidence:?}"),
            format!("{fresh_evidence:?}")
        );
        assert_eq!(shared_limitations.len(), fresh_limitations.len());
        Ok(())
    }

    /// #11870: the start withholds when the owner's name is mentioned anywhere
    /// but in the placed weak read; a sibling test that does not mention it
    /// does not.
    #[test]
    fn any_other_mention_of_the_owner_name_withholds_a_private_field_seam() -> Result<(), String> {
        let head = "pub struct C {\n    count: u32,\n}\n\nimpl C {\n    pub fn new() -> Self {\n        C { count: 0 }\n    }\n\n    pub fn bump(&mut self) {\n        self.count = 2;\n    }\n}\n\n#[cfg(test)]\nmod tests {\n    use super::*;\n\n    #[test]\n    fn a() {\n        let mut c = C::new();\n        c.bump();\n        assert!(c.count > 0);\n    }\n";
        let with = |extra: &str| format!("{head}{extra}}}\n");
        let seams = |lib: &str, others: &[(&str, &str)]| -> Result<usize, String> {
            let mut files = vec![("src/counter.rs", lib)];
            files.extend_from_slice(others);
            Ok(written_field_seam_files(&files)?.len())
        };
        // The placed weak read alone, and beside a sibling test that never
        // names the owner, starts.
        assert_eq!(seams(&with(""), &[])?, 1);
        assert_eq!(
            seams(
                &with("\n    #[test]\n    fn sibling() {\n        assert_eq!(1 + 1, 2);\n    }\n"),
                &[]
            )?,
            1
        );
        // Another test that names the owner withholds: ignored, should_panic,
        // a plain second test, a method value, a turbofish.
        for extra in [
            "\n    #[test]\n    #[ignore]\n    fn b() {\n        let mut c = C::new();\n        c.bump();\n    }\n",
            "\n    #[test]\n    #[should_panic]\n    fn b() {\n        let mut c = C::new();\n        c.bump();\n    }\n",
            "\n    #[test]\n    fn b() {\n        let mut c = C::new();\n        c.bump();\n        assert_eq!(c.count, 2);\n    }\n",
            "\n    #[test]\n    fn b() {\n        let mut v = vec![C::new()];\n        v.iter_mut().for_each(C::bump);\n    }\n",
            "\n    #[test]\n    fn b() {\n        let mut c = C::new();\n        c.bump::<u8>();\n    }\n",
        ] {
            assert_eq!(seams(&with(extra), &[])?, 0, "{extra}");
        }
        // Another file, and a name collision with an unrelated type, withhold.
        assert_eq!(
            seams(
                &with(""),
                &[("src/other.rs", "pub fn go(d: &mut D) {\n    d.bump();\n}\n")]
            )?,
            0
        );
        assert_eq!(
            seams(
                &with(""),
                &[("src/other.rs", "// calls bump( somewhere\npub fn go() {}\n")]
            )?,
            0
        );
        // A `fn bump` definition elsewhere is no mention.
        assert_eq!(
            seams(&with(""), &[("src/other.rs", "pub fn bump() {}\n")])?,
            1
        );
        Ok(())
    }

    /// A cancelled run reports the cancellation from the non-public field
    /// admission instead of silently dropping seams.
    #[test]
    fn a_cancelled_inventory_reports_the_cancellation_from_field_admission() -> Result<(), String> {
        let source = "pub struct C {\n    count: u32,\n}\n\nimpl C {\n    pub fn bump(&mut self) {\n        self.count = 2;\n    }\n}\n";
        let path = PathBuf::from("src/counter.rs");
        let index = index_from_files(&[(path.clone(), source)])?;
        let token = cancellation::AnalysisCancellationToken::new();
        token.cancel(cancellation::AnalysisAbortKind::Cancelled);
        let cancelled = cancellation::with_token(&token, || {
            inventory_seams_from_index_checked(std::slice::from_ref(&path), &index)
        });
        assert!(cancelled.is_err(), "{cancelled:?}");
        // The same inventory without a cancelled token completes.
        let completed = inventory_seams_from_index_checked(&[path], &index)?;
        assert!(
            completed.is_empty(),
            "no test reads the field: {completed:?}"
        );
        Ok(())
    }

    #[test]
    fn field_write_seam_requires_the_written_field_only_for_the_last_plain_self_write()
    -> Result<(), String> {
        let wrap = |body: &str| {
            format!(
                "pub struct C {{ pub count: u32, pub label: u32 }}\nimpl C {{\n    pub fn bump(&mut self) {{\n{body}\n    }}\n}}\n"
            )
        };
        // A last top-level write names the written field, not the statement.
        assert_eq!(
            written_field_seams(&wrap("        self.count += 1;"))?,
            vec![("self.count += 1".to_string(), "count".to_string())]
        );
        // A builder's tail `self` is the hand-off, not a later write.
        let builder = "pub struct R { pub timeout: u32 }\nimpl R {\n    pub fn timeout(mut self, t: u32) -> Self {\n        self.timeout = t * 2;\n        self\n    }\n}\n";
        assert_eq!(
            written_field_seams(builder)?,
            vec![("self.timeout = t * 2".to_string(), "timeout".to_string())]
        );
        // Of two writes, only the last is the owner's last word.
        assert_eq!(
            written_field_seams(&wrap("        self.count += 1;\n        self.count = 0;"))?,
            vec![("self.count = 0".to_string(), "count".to_string())]
        );
        // A private or crate-scoped field is out of a test's reach, so its
        // write has no seam.
        assert_eq!(
            written_field_seams(
                &wrap("        self.count += 1;").replace("pub count", "pub(crate) count")
            )?,
            Vec::<(String, String)>::new()
        );
        assert_eq!(
            written_field_seams(&wrap("        self.count += 1;").replace("pub count", "count"))?,
            Vec::<(String, String)>::new()
        );
        // No seam where the write is not the owner's last word on the field,
        // is conditional, or sits on a nested path.
        for body in [
            "        self.count += 1;\n        self.reset();",
            "        self.count += 1;\n        helper(self);",
            "        if self.label > 0 { self.count += 1; }",
            "        for _ in 0..2 { self.count += 1; }",
            "        self.inner.count += 1;",
        ] {
            assert_eq!(
                written_field_seams(&wrap(body))?,
                Vec::<(String, String)>::new(),
                "{body}"
            );
        }
        Ok(())
    }

    #[test]
    fn seam_inventory_omits_seams_with_no_owner_function() -> Result<(), String> {
        let path = PathBuf::from("src/orphan.rs");
        // A bare `if` at module scope has no owner function. The walker
        // must skip it so `RepoSeam.owner` is always meaningful.
        let source = "pub const X: i32 = if true { 1 } else { 0 };\n";
        let index = index_from_files(&[(path.clone(), source)])?;
        let seams = inventory_seams_from_index(&[path], &index);

        for seam in &seams {
            if seam.owner().is_empty() {
                return Err("seam emitted with empty owner".to_string());
            }
        }
        Ok(())
    }

    #[test]
    fn seam_inventory_maps_call_sites_to_call_presence_and_side_effect_sink() -> Result<(), String>
    {
        let path = PathBuf::from("src/service.rs");
        let source = r#"
pub fn run(flag: bool) {
    if flag {
        notify();
    }
}

fn notify() {}
"#;
        let index = index_from_files(&[(path.clone(), source)])?;
        let seams = inventory_seams_from_index(&[path], &index);
        let kinds = seams.iter().map(|s| s.kind().as_str()).collect::<Vec<_>>();
        assert!(
            kinds.contains(&SeamKind::CallPresence.as_str()),
            "expected a CallPresence seam, got {kinds:?}"
        );
        let call_presence = seams
            .iter()
            .find(|s| s.kind() == SeamKind::CallPresence)
            .ok_or("CallPresence seam kind should have a matching seam")?;
        assert!(matches!(
            call_presence.required_discriminator(),
            RequiredDiscriminator::CallSite { .. }
        ));
        assert_eq!(call_presence.expected_sink(), ExpectedSink::SideEffect);
        Ok(())
    }

    #[test]
    fn seam_inventory_keeps_call_presence_only_for_calls_whose_value_is_discarded()
    -> Result<(), String> {
        // #6677: deleting a call whose value feeds a consumer does not
        // compile, so no mutant asks whether tests notice the call is gone.
        let path = PathBuf::from("src/code.rs");
        let source = r#"
pub fn parse_code(s: &str, log: &mut Vec<u32>) -> Result<u32, CodeError> {
    if s.len() < 4 {
        return Err(short_error());
    }
    let d = digit(s).ok_or(CodeError::NotDigit)?;
    let total = scale(d) + offset();
    for c in chars(s) {
        log.push(c);
    }
    notify(d);
    validate(d)?;
    let _ = announce(d);
    let _guard = lock(d);
    let label = match kind(d) {
        0 => zero_label(),
        _ => other_label(),
    };
    let run = || refresh(d);
    while ready() {
        tick();
    }
    sink(label, run);
    Ok(finish(total))
}

pub fn tail_discarded(x: u32) {
    record(x)
}

pub fn early_unit_return(x: u32) {
    if x == 0 {
        return reset(x);
    }
    _ = drop_me(x);
}

pub fn spaced_unit(x: u32) -> ( ) {
    spaced(x)
}

pub fn future_tail(x: u32) -> impl Future<Output = ()> {
    async move { work(x).await }
}

pub fn checked(x: u32) -> Result<(), CodeError> {
    commit(x)
}

pub fn loop_value(x: u32) -> u32 {
    let found = loop {
        break search(x);
    };
    let tagged = 'outer: {
        for step in 0..x {
            if step > 2 {
                break 'outer probe(step);
            }
        }
        0
    };
    loop {
        break flush(x);
    }
    while x > 0 {
        break;
    }
    found + tagged
}

pub fn positions(x: u32, v: &[u32]) -> u32 {
    let a = pair(x).0;
    let b = v[slot(x)];
    let c = [elem(x), 1];
    let t = (tup(x), 2);
    let p = Point { y: field_init(x) };
    let r = 0..bound(x);
    let n = !flag(x);
    let w = &borrowed(x);
    let k = (wrapped(x)) as u64;
    let m = if let Some(z) = maybe(x) { z } else { 0 };
    match x {
        _ if guard(x) => 1,
        _ => 0,
    }
}
"#;
        let index = index_from_files(&[(path.clone(), source)])?;
        let seams = inventory_seams_from_index(std::slice::from_ref(&path), &index);
        let call_presence = seams
            .iter()
            .filter(|seam| seam.kind() == SeamKind::CallPresence)
            .map(|seam| seam.expression().to_string())
            .collect::<Vec<_>>();
        let mut expected = vec![
            "announce(d)".to_string(),
            "drop_me(x)".to_string(),
            "flush(x)".to_string(),
            "lock(d)".to_string(),
            "reset(x)".to_string(),
            "spaced(x)".to_string(),
            "work(x)".to_string(),
            "log.push(c)".to_string(),
            "notify(d)".to_string(),
            "record(x)".to_string(),
            "refresh(d)".to_string(),
            "sink(label, run)".to_string(),
            "tick()".to_string(),
            "validate(d)".to_string(),
        ];
        let mut observed = call_presence.clone();
        observed.sort();
        expected.sort();
        assert_eq!(observed, expected, "call_presence seams: {call_presence:?}");

        // The consumer seams stay, and the diff-scope `call_deletion` shapes
        // are still emitted for every call, consumed or not.
        let kinds = seams.iter().map(|seam| seam.kind()).collect::<Vec<_>>();
        assert!(kinds.contains(&SeamKind::PredicateBoundary), "{kinds:?}");
        assert!(kinds.contains(&SeamKind::ReturnValue), "{kinds:?}");
        let facts = RaRustSyntaxAdapter.summarize_file(&path, source)?;
        let consumed = facts
            .probe_shapes
            .iter()
            .filter(|shape| shape.kind == ProbeShapeKind::CallDeletion && shape.value_consumed)
            .map(|shape| shape.text.as_str())
            .collect::<Vec<_>>();
        for call in [
            "s.len()",
            "short_error()",
            "digit(s)",
            "digit(s).ok_or(CodeError::NotDigit)",
            "scale(d)",
            "offset()",
            "chars(s)",
            "kind(d)",
            "zero_label()",
            "other_label()",
            "ready()",
            "finish(total)",
            "Ok(finish(total))",
            "commit(x)",
            "search(x)",
            "probe(step)",
            "pair(x)",
            "slot(x)",
            "elem(x)",
            "tup(x)",
            "field_init(x)",
            "bound(x)",
            "flag(x)",
            "borrowed(x)",
            "wrapped(x)",
            "maybe(x)",
            "guard(x)",
        ] {
            assert!(
                consumed.contains(&call),
                "{call} should read consumed: {consumed:?}"
            );
        }
        Ok(())
    }

    #[test]
    fn seam_inventory_keeps_call_presence_for_a_same_module_unit_type_alias() -> Result<(), String>
    {
        // #7101: a same-module `type X = ();` return is unit, so the tail
        // call keeps `call_presence`. A non-unit alias, a qualified path,
        // a chained alias, `Self::Output`, cfg-gated aliases, competing
        // same-name imports, and const/static block shadows stay consumed.
        let path = PathBuf::from("src/alias.rs");
        let source = r#"
type Unit = ();
type Spaced = ( );
type Value = u32;
type Nested = Unit;

pub fn unit_alias_tail() -> Unit {
    notify()
}

pub fn spaced_alias_tail() -> Spaced {
    spaced_notify()
}

pub fn early_unit_alias(x: u32) -> Unit {
    if x == 0 {
        return reset();
    }
    work()
}

pub fn non_unit_alias_tail() -> Value {
    produce()
}

pub fn qualified_alias_tail() -> self::Unit {
    crate_notify()
}

pub fn chained_alias_tail() -> Nested {
    chained_notify()
}

mod other {
    type Unit = ();
    pub fn inner_unit_tail() -> Unit {
        inner_notify()
    }
}

pub fn other_module_alias() -> other::Unit {
    other_notify()
}

struct Holder;
trait Make {
    type Output;
    fn assoc_unit() -> Self::Output;
}
impl Make for Holder {
    type Output = ();
    fn assoc_unit() -> Self::Output {
        impl_notify()
    }
}

pub fn outer_with_shadow() {
    type Unit = u32;
    fn inner_shadow() -> Unit {
        nested_shadow_notify()
    }
    let _ = inner_shadow();
}

pub fn outer_nested_unit() {
    fn inner_unit() -> Unit {
        nested_unit_notify()
    }
    inner_unit()
}

pub fn generic_shadow<Unit>() -> Unit {
    generic_notify()
}

struct GenericHolder<Unit>(Unit);
impl<Unit> GenericHolder<Unit> {
    fn method_generic() -> Unit {
        method_generic_notify()
    }
}

#[doc = "unconditional"]
type Allowed = ();
pub fn allowed_alias_tail() -> Allowed {
    allowed_notify()
}

#[cfg_attr(test, allow(dead_code))]
type CfgAttrAllowed = ();
pub fn cfg_attr_allow_tail() -> CfgAttrAllowed {
    cfg_attr_allow_notify()
}

#[cfg_attr(windows, cfg(test))]
type NestedCfg = ();
pub fn nested_cfg_tail() -> NestedCfg {
    nested_cfg_notify()
}

pub fn const_generic_unit<const Unit: usize>() -> Unit {
    const_generic_notify()
}

type r#RawUnit = ();
pub fn raw_alias_tail() -> RawUnit {
    raw_alias_notify()
}

pub fn raw_return_tail() -> r#Unit {
    raw_return_notify()
}

pub fn raw_generic_shadow<r#Unit>() -> Unit {
    raw_generic_notify()
}

#[expect(non_camel_case_types)]
type unit = ();
pub fn expect_alias_tail() -> unit {
    expect_notify()
}

#[cfg_attr(test, expect(non_camel_case_types))]
type cfg_attr_expect = ();
pub fn cfg_attr_expect_tail() -> cfg_attr_expect {
    cfg_attr_expect_notify()
}

#[rewrite_unit]
type Rewritten = ();
pub fn rewritten_alias_tail() -> Rewritten {
    rewritten_notify()
}

#[cfg_attr(test, rewrite_unit)]
type CfgAttrRewritten = ();
pub fn cfg_attr_rewritten_tail() -> CfgAttrRewritten {
    cfg_attr_rewritten_notify()
}

#[rewrite_fn]
pub fn rewritten_fn_tail() -> Unit {
    rewritten_fn_notify()
}

#[cfg_attr(test, rewrite_fn)]
pub fn cfg_attr_rewritten_fn_tail() -> Unit {
    cfg_attr_rewritten_fn_notify()
}

#[inline]
pub fn inline_alias_tail() -> Unit {
    inline_notify()
}

#[rewrite_impl]
impl Holder {
    fn rewritten_impl_method() -> Unit {
        rewritten_impl_notify()
    }
}

#[rewrite_mod]
mod rewritten {
    type Unit = ();
    pub fn rewritten_mod_tail() -> Unit {
        rewritten_mod_notify()
    }
}

#[cfg_attr(test, doc = "note, cfg(test)")]
type DocComma = ();
pub fn doc_comma_tail() -> DocComma {
    doc_comma_notify()
}

#[cfg_attr /* keep */ (test, allow(dead_code))]
type CommentedAllow = ();
pub fn commented_cfg_attr_allow_tail() -> CommentedAllow {
    commented_cfg_attr_allow_notify()
}

#[cfg /* off */ (windows)]
type CommentedCfg = ();
pub fn commented_cfg_tail() -> CommentedCfg {
    commented_cfg_notify()
}

#[r#cfg(windows)]
type RawCfg = ();
pub fn raw_cfg_tail() -> RawCfg {
    raw_cfg_notify()
}

#[cfg_attr /* off */ (windows, cfg(test))]
type CommentedNestedCfg = ();
pub fn commented_nested_cfg_tail() -> CommentedNestedCfg {
    commented_nested_cfg_notify()
}

#[cfg(windows)]
type CfgUnit = ();
mod cfg_other {
    pub type CfgUnit = u32;
}
#[cfg(not(windows))]
use cfg_other::CfgUnit;
pub fn cfg_alias_tail() -> CfgUnit {
    cfg_notify()
}

const _: () = {
    type Unit = u32;
    fn inner_const() -> Unit {
        const_shadow_notify()
    }
};

static SHADOW: () = {
    type Unit = u32;
    fn inner_static() -> Unit {
        static_shadow_notify()
    }
};
"#;
        let index = index_from_files(&[(path.clone(), source)])?;
        let seams = inventory_seams_from_index(std::slice::from_ref(&path), &index);
        let mut call_presence = seams
            .iter()
            .filter(|seam| seam.kind() == SeamKind::CallPresence)
            .map(|seam| seam.expression().to_string())
            .collect::<Vec<_>>();
        call_presence.sort();
        let mut expected = vec![
            "notify()".to_string(),
            "spaced_notify()".to_string(),
            "reset()".to_string(),
            "work()".to_string(),
            "inner_notify()".to_string(),
            "inner_shadow()".to_string(),
            "inner_unit()".to_string(),
            "allowed_notify()".to_string(),
            "cfg_attr_allow_notify()".to_string(),
            "const_generic_notify()".to_string(),
            "raw_alias_notify()".to_string(),
            "raw_return_notify()".to_string(),
            "commented_cfg_attr_allow_notify()".to_string(),
            "doc_comma_notify()".to_string(),
            "expect_notify()".to_string(),
            "cfg_attr_expect_notify()".to_string(),
            "inline_notify()".to_string(),
        ];
        expected.sort();
        assert_eq!(
            call_presence, expected,
            "call_presence seams: {call_presence:?}"
        );
        Ok(())
    }

    #[test]
    fn seam_inventory_skips_inline_test_functions_inside_production_files() -> Result<(), String> {
        let path = PathBuf::from("src/lib.rs");
        let source = r#"
pub fn production_fn(x: i32) -> bool {
    x > 0
}

#[cfg(test)]
mod tests {
    #[test]
    fn inline_test() {
        assert!(2 > 1);
    }
}
"#;
        let index = index_from_files(&[(path.clone(), source)])?;
        let seams = inventory_seams_from_index(&[path], &index);
        let owners = seams.iter().map(|s| s.owner()).collect::<Vec<_>>();
        assert!(
            !owners.iter().any(|owner| owner.contains("inline_test")),
            "expected inline #[test] owner to be filtered out, got owners {owners:?}"
        );
        Ok(())
    }

    #[test]
    fn seam_inventory_maps_rich_production_source_to_supported_seam_kinds() -> Result<(), String> {
        let path = PathBuf::from("src/quotes.rs");
        let source = r#"
pub fn classify(amount: i32, service: &mut Service) -> Result<Quote, Error> {
    if amount >= 100 {
        service.publish(
            Event::Discounted,
        );
        return Ok(Quote {
            total: 90,
        });
    }

    match amount {
        0 => Err(Error::Zero),
        _ => Ok(Quote { total: amount }),
    }
}
"#;
        let index = index_from_files(&[(path.clone(), source)])?;
        let seams = inventory_seams_from_index(&[path], &index);
        let kinds = seams.iter().map(|seam| seam.kind()).collect::<Vec<_>>();

        for required in [
            SeamKind::PredicateBoundary,
            SeamKind::ReturnValue,
            SeamKind::ErrorVariant,
            SeamKind::FieldConstruction,
            SeamKind::SideEffect,
            SeamKind::MatchArm,
            SeamKind::CallPresence,
        ] {
            assert!(
                kinds.contains(&required),
                "expected SeamKind::{required:?} to be inventoried, got {kinds:?}"
            );
        }
        Ok(())
    }

    // -- Cache wiring integration tests -------------------------------
    //
    // These exercise the `inventory_classified_seams_at` -> cache load
    // -> uncached fallback -> cache store loop end-to-end against a
    // real on-disk workspace. They are paired with the unit tests in
    // `analysis::seam_cache::tests` (which characterize the cache
    // module in isolation).

    /// FNV-style unique-ish suffix so tempdir names do not collide
    /// when tests run in parallel.
    fn unique_suffix() -> String {
        use std::time::{SystemTime, UNIX_EPOCH};
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(0);
        format!("{}-{:x}", std::process::id(), nanos)
    }

    pub(super) fn make_tempdir(label: &str) -> Result<PathBuf, String> {
        let dir = std::env::temp_dir().join(format!("ripr-inv-{label}-{}", unique_suffix()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).map_err(|err| format!("create {}: {err}", dir.display()))?;
        Ok(dir)
    }

    #[cfg(unix)]
    #[test]
    fn identity_read_ignores_a_config_link_that_leaves_the_root() -> Result<(), String> {
        let base = make_tempdir("identity-link-escape")?;
        let root = base.join("repo");
        let ripr = root.join(".ripr");
        std::fs::create_dir_all(&ripr).map_err(|err| err.to_string())?;
        let outside = base.join("outside.toml");
        std::fs::write(&outside, "outside_key = 1\n").map_err(|err| err.to_string())?;
        std::fs::write(ripr.join("inside.toml"), "inside_key = 1\n")
            .map_err(|err| err.to_string())?;
        std::os::unix::fs::symlink(&outside, ripr.join("suppressions.toml"))
            .map_err(|err| err.to_string())?;
        std::os::unix::fs::symlink(ripr.join("inside.toml"), ripr.join("test_intent.toml"))
            .map_err(|err| err.to_string())?;
        let escaped = super::read_optional(&root, Path::new(".ripr/suppressions.toml"));
        let contained = super::read_optional(&root, Path::new(".ripr/test_intent.toml"));
        let missing = super::read_optional(&root, Path::new(".ripr/absent.toml"));
        let _ = std::fs::remove_dir_all(&base);
        assert_eq!(
            escaped, None,
            "outside bytes must not feed the workspace identity"
        );
        assert_eq!(contained.as_deref(), Some("inside_key = 1\n"));
        assert_eq!(missing, None);
        Ok(())
    }

    pub(super) fn write_file(path: &Path, content: &str) -> Result<(), String> {
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent)
                .map_err(|err| format!("mkdir {}: {err}", parent.display()))?;
        }
        std::fs::write(path, content).map_err(|err| format!("write {}: {err}", path.display()))
    }

    /// #6944: the files pilot names as left out of its ranking. Generated
    /// files are dropped as in `ripr check`, sources outside every diff-only
    /// shape are not named, and a root below a `src` directory still finds
    /// its own manifest.
    #[test]
    fn diff_only_rust_files_names_build_scripts_and_automation_only() -> Result<(), String> {
        use super::workspace::DiffOnlySource;
        let temp = make_tempdir("diff-only")?;
        let root = temp.join("src").join("shop");
        let files = [
            (
                "Cargo.toml",
                "[package]\nname = 'shop'\nversion = '0.1.0'\n",
            ),
            ("build.rs", "fn main() {}\n"),
            ("src/lib.rs", "pub fn f() -> bool { true }\n"),
            ("lib/stray.rs", "pub fn g() {}\n"),
            (
                "xtask/Cargo.toml",
                "[package]\nname = 'xtask'\nversion = '0.1.0'\n",
            ),
            ("xtask/src/main.rs", "mod gen;\nfn main() {}\n"),
            ("xtask/src/gen.rs", "// @generated\npub fn h() {}\n"),
            ("tests/fixtures/case.rs", "fn main() {}\n"),
        ];
        for (path, content) in files {
            write_file(&root.join(path), content)?;
        }
        let changed = files
            .iter()
            .map(|(path, _)| PathBuf::from(path))
            .filter(|path| path.extension().is_some_and(|ext| ext == "rs"))
            .collect::<Vec<_>>();
        // A changed path absent from the working tree is not named.
        let mut changed = changed;
        changed.push(PathBuf::from("xtask/src/absent.rs"));
        #[cfg(unix)]
        {
            std::os::unix::fs::symlink(root.join("build.rs"), root.join("xtask/src/link.rs"))
                .map_err(|err| format!("symlink: {err}"))?;
            changed.push(PathBuf::from("xtask/src/link.rs"));
            // A build script below a symlinked directory (here, a package
            // outside the checkout) is refused too.
            let outside = temp.join("outside");
            write_file(
                &outside.join("Cargo.toml"),
                "[package]\nname = 'outside'\nversion = '0.1.0'\n",
            )?;
            write_file(&outside.join("build.rs"), "fn main() {}\n")?;
            std::os::unix::fs::symlink(&outside, root.join("linked"))
                .map_err(|err| format!("symlink: {err}"))?;
            changed.push(PathBuf::from("linked/build.rs"));
        }
        let named = diff_only_rust_files(&root, &RiprConfig::default(), &changed);
        let _ = std::fs::remove_dir_all(&temp);
        assert_eq!(
            named,
            vec![
                (PathBuf::from("build.rs"), DiffOnlySource::BuildScript),
                (
                    PathBuf::from("xtask/src/main.rs"),
                    DiffOnlySource::RepoAutomation
                ),
            ]
        );
        Ok(())
    }

    /// Rewrite `path` with identical content until the inode change time
    /// advances, so ctime-based assertions hold on filesystems with coarse
    /// timestamp granularity. Bounded so a filesystem that never bumps
    /// ctime fails the test loudly instead of hanging.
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
            std::thread::sleep(Duration::from_millis(2));
        }
        Err("filesystem ctime never advanced; ctime assertions cannot run here".to_string())
    }

    fn cache_dir_under(root: &Path) -> PathBuf {
        root.join("target")
            .join("ripr")
            .join("cache")
            .join("repo-seam-facts")
            .join(super::super::seam_cache::CACHE_SCHEMA_VERSION)
    }

    fn count_cache_dir_under(root: &Path) -> PathBuf {
        root.join("target")
            .join("ripr")
            .join("cache")
            .join("repo-seam-counts")
            .join(crate::analysis::seam_cache::COUNT_CACHE_SCHEMA_VERSION)
    }

    fn compact_cache_dir_under(root: &Path) -> PathBuf {
        root.join("target")
            .join("ripr")
            .join("cache")
            .join("repo-compact-classified-seams")
            .join(super::super::seam_cache::COMPACT_CLASSIFIED_SEAM_CACHE_SCHEMA_VERSION)
    }

    fn list_cache_entries(root: &Path) -> Result<Vec<PathBuf>, String> {
        let dir = cache_dir_under(root);
        list_entries(&dir)
    }

    fn list_count_cache_entries(root: &Path) -> Result<Vec<PathBuf>, String> {
        let dir = count_cache_dir_under(root);
        list_entries(&dir)
    }

    /// Count the authoritative compact-family entries under the workspace.
    /// A completed compact generation may be monolithic (one file in the
    /// plain layer) or windowed (one manifest per key in the sharded layer),
    /// so both layers are counted the way the reader counts them.
    pub(crate) fn list_compact_cache_entries(root: &Path) -> Result<Vec<PathBuf>, String> {
        // A completed compact generation may be monolithic or windowed.
        // Count authoritative entries, not the number of staged shard files.
        RepoSeamFactCache::at_compact_classified(root).stored_entry_paths()
    }

    fn list_entries(dir: &Path) -> Result<Vec<PathBuf>, String> {
        if !dir.exists() {
            return Ok(Vec::new());
        }
        let mut out = Vec::new();
        for entry in
            std::fs::read_dir(dir).map_err(|err| format!("read {}: {err}", dir.display()))?
        {
            let entry = entry.map_err(|err| format!("read entry: {err}"))?;
            out.push(entry.path());
        }
        out.sort();
        Ok(out)
    }

    #[test]
    fn effective_oracle_policy_invalidates_classified_cache() -> Result<(), String> {
        use crate::domain::{OracleKind, OracleStrength};
        let mut stale_rows = Vec::new();
        for loaded in [false, true] {
            let root = make_tempdir(if loaded {
                "policy-loaded"
            } else {
                "policy-absent"
            })?;
            struct OwnedRoot(PathBuf);
            impl Drop for OwnedRoot {
                fn drop(&mut self) {
                    let _ = std::fs::remove_dir_all(&self.0);
                }
            }
            let _owned = OwnedRoot(root.clone());
            write_file(
                &root.join("src/lib.rs"),
                r#"
pub fn reject(value: i32) -> Result<i32, ()> {
    if value > 0 { Ok(value) } else { Err(()) }
}
#[cfg(test)]
mod tests {
    use super::reject;
    #[test]
    fn rejects_negative() { assert!(reject(-1).is_err()); }
}
"#,
            )?;
            let mut original = RiprConfig::default();
            if loaded {
                write_file(
                    &root.join("ripr.toml"),
                    "[oracles]\nbroad_error_strength = \"weak\"\n",
                )?;
                original = crate::config::load_for_root(&root)?;
                assert!(original.source_text.is_some());
            }
            let strengths = |classified: &[ClassifiedSeam]| -> Result<Vec<OracleStrength>, String> {
                let values = classified
                    .iter()
                    .flat_map(|seam| &seam.evidence.related_tests)
                    .filter(|test| test.oracle_kind == OracleKind::BroadError)
                    .map(|test| test.oracle_strength.clone())
                    .collect::<Vec<_>>();
                if values.is_empty() {
                    return Err("fixture must retain a BroadError related-test oracle".into());
                }
                Ok(values)
            };
            let cold = inventory_classified_seams_report_at_with_config(&root, &original)?;
            let cold_strengths = strengths(&cold.classified)?;
            assert!(
                cold_strengths
                    .iter()
                    .all(|strength| *strength == OracleStrength::Weak)
            );
            let unchanged = inventory_classified_seams_report_at_with_config(&root, &original)?;
            assert_eq!(
                serde_json::to_value(&unchanged.classified).map_err(|e| e.to_string())?,
                serde_json::to_value(&cold.classified).map_err(|e| e.to_string())?
            );
            if list_cache_entries(&root)?.len() != 1 {
                return Err(
                    "cold and unchanged runs must populate one classified cache entry".into(),
                );
            }
            let mut changed = original.clone();
            changed.oracles.broad_error_strength = OracleStrength::Strong;
            assert_eq!(changed.source_text, original.source_text);
            let fresh = inventory_classified_seams_uncached_with_config(&root, &changed)?;
            let fresh_strengths = strengths(&fresh)?;
            assert!(
                fresh_strengths
                    .iter()
                    .all(|strength| *strength == OracleStrength::Strong)
            );
            let warm = inventory_classified_seams_report_at_with_config(&root, &changed)?;
            let warm_strengths = strengths(&warm.classified)?;
            eprintln!(
                "policy row loaded={loaded}: cold={cold_strengths:?} fresh={fresh_strengths:?} warm={warm_strengths:?}; seams={}",
                cold.classified.len()
            );
            if warm_strengths
                .iter()
                .any(|strength| *strength != OracleStrength::Strong)
            {
                stale_rows.push(loaded);
            }
        }
        assert!(
            stale_rows.is_empty(),
            "changed effective policy served stale Weak oracle strength in rows loaded={stale_rows:?}"
        );
        Ok(())
    }

    #[test]
    fn effective_snapshot_policy_invalidates_full_and_compact_caches() -> Result<(), String> {
        // The cold/warm comparison reads the effective seam limit twice; hold
        // the cap mutators so a concurrent pilot or repair test cannot move
        // it between the reads (#12421).
        let _seam_limit_mutators = hold_seam_limit_mutators();
        use crate::analysis::seams::SeamGripClass;
        use crate::domain::{OracleKind, OracleStrength};
        for loaded in [false, true] {
            let root = make_tempdir(if loaded {
                "snapshot-loaded"
            } else {
                "snapshot-absent"
            })?;
            struct OwnedRoot(PathBuf);
            impl Drop for OwnedRoot {
                fn drop(&mut self) {
                    let _ = std::fs::remove_dir_all(&self.0);
                }
            }
            let _owned = OwnedRoot(root.clone());
            write_file(
                &root.join("src/lib.rs"),
                r#"
pub fn discount(amount: i32, threshold: i32) -> i32 { amount - threshold }
#[cfg(test)] mod tests {
    use super::discount;
    #[test] fn snapshots_discount() { insta::assert_snapshot!(discount(12, 10)); }
}
"#,
            )?;
            // A single numeric return keeps this policy control independent
            // of comparison-boundary pairing. Require that one seam throughout.
            // The committed expected file is what lets the file-backed
            // snapshot discriminate at all (#12189); this test varies only
            // the configured strength.
            write_file(
                &root.join("src/snapshots/krate__tests__snapshots_discount.snap"),
                "---\nsource: src/lib.rs\nexpression: discount(12, 10)\n---\n2\n",
            )?;
            let medium = if loaded {
                write_file(
                    &root.join("ripr.toml"),
                    "[oracles]\nsnapshot_strength = \"medium\"\n",
                )?;
                crate::config::load_for_root(&root)?
            } else {
                RiprConfig::default()
            };
            assert_eq!(medium.source_text.is_some(), loaded);
            let mut weak = medium.clone();
            weak.oracles.snapshot_strength = OracleStrength::Weak;
            assert_eq!(medium.source_text, weak.source_text);
            let check = |seams: &[ClassifiedSeam],
                         strength: OracleStrength,
                         class: SeamGripClass,
                         full: bool|
             -> Result<(), String> {
                assert_eq!(
                    seams.len(),
                    1,
                    "snapshot fixture must retain exactly its return-value seam"
                );
                let returned = seams
                    .iter()
                    .find(|entry| entry.seam.kind() == SeamKind::ReturnValue)
                    .ok_or("missing return-value seam")?;
                assert_eq!(returned.class, class);
                if full {
                    let related = returned
                        .evidence
                        .related_tests
                        .iter()
                        .find(|test| test.test_name.ends_with("snapshots_discount"))
                        .ok_or("missing exact snapshot related test")?;
                    assert_eq!(related.oracle_kind, OracleKind::Snapshot);
                    assert_eq!(related.oracle_strength, strength);
                } else {
                    assert!(
                        returned.evidence.related_tests.is_empty(),
                        "compact facts omit related-test payloads"
                    );
                }
                let strong = seams
                    .iter()
                    .filter(|entry| entry.class == SeamGripClass::StronglyGripped)
                    .count();
                let weak_count = seams
                    .iter()
                    .filter(|entry| entry.class == SeamGripClass::WeaklyGripped)
                    .count();
                assert_eq!(
                    (strong, weak_count),
                    if class == SeamGripClass::StronglyGripped {
                        (1, 0)
                    } else {
                        (0, 1)
                    }
                );
                Ok(())
            };
            let cold = inventory_classified_seams_report_at_with_config(&root, &medium)?;
            check(
                &cold.classified,
                OracleStrength::Medium,
                SeamGripClass::StronglyGripped,
                true,
            )?;
            let counts = inventory_seam_grip_class_counts_at_with_config(&root, &medium)?;
            assert_eq!(counts.analyzed_seams(), 1);
            assert_eq!(counts.count_for(SeamGripClass::StronglyGripped), 1);
            assert_eq!(counts.count_for(SeamGripClass::WeaklyGripped), 0);
            let compact_cold = inventory_compact_classified_seams_at_with_config(&root, &medium)?;
            check(
                &compact_cold,
                OracleStrength::Medium,
                SeamGripClass::StronglyGripped,
                false,
            )?;
            let unchanged = inventory_classified_seams_report_at_with_config(&root, &medium)?;
            assert_eq!(
                serde_json::to_value(&cold.classified).map_err(|e| e.to_string())?,
                serde_json::to_value(&unchanged.classified).map_err(|e| e.to_string())?
            );
            let fresh = inventory_classified_seams_uncached_with_config(&root, &weak)?;
            check(
                &fresh,
                OracleStrength::Weak,
                SeamGripClass::WeaklyGripped,
                true,
            )?;
            let warm = inventory_classified_seams_report_at_with_config(&root, &weak)?;
            check(
                &warm.classified,
                OracleStrength::Weak,
                SeamGripClass::WeaklyGripped,
                true,
            )?;
            assert_eq!(
                serde_json::to_value(&warm.classified).map_err(|e| e.to_string())?,
                serde_json::to_value(&fresh).map_err(|e| e.to_string())?
            );
            let counts = inventory_seam_grip_class_counts_at_with_config(&root, &weak)?;
            assert_eq!(counts.analyzed_seams(), 1);
            assert_eq!(counts.count_for(SeamGripClass::StronglyGripped), 0);
            assert_eq!(counts.count_for(SeamGripClass::WeaklyGripped), 1);
            let compact_warm = inventory_compact_classified_seams_at_with_config(&root, &weak)?;
            check(
                &compact_warm,
                OracleStrength::Weak,
                SeamGripClass::WeaklyGripped,
                false,
            )?;
            let reverse = inventory_classified_seams_report_at_with_config(&root, &medium)?;
            check(
                &reverse.classified,
                OracleStrength::Medium,
                SeamGripClass::StronglyGripped,
                true,
            )?;
            let compact_reverse =
                inventory_compact_classified_seams_at_with_config(&root, &medium)?;
            check(
                &compact_reverse,
                OracleStrength::Medium,
                SeamGripClass::StronglyGripped,
                false,
            )?;
            assert_eq!(list_cache_entries(&root)?.len(), 2);
            assert_eq!(list_compact_cache_entries(&root)?.len(), 2);
            let baseline_key = workspace_cache_key_at_with_config(&root, &medium)?;
            for policy in 0..3 {
                let mut changed = medium.clone();
                match policy {
                    0 => changed.oracles.snapshot_strength = OracleStrength::Weak,
                    1 => changed.oracles.mock_expectation_strength = OracleStrength::Strong,
                    _ => changed.oracles.broad_error_strength = OracleStrength::Strong,
                }
                let content_key = collect_workspace_state(&root, &changed)?.cache_key();
                let fingerprint_key = workspace_cache_key_at_with_config(&root, &changed)?;
                assert_ne!(baseline_key.config_hash, content_key.config_hash);
                assert_eq!(content_key, fingerprint_key);
                let (export_key, file_keys) = current_cache_keys_at(&root, &changed)?;
                assert_eq!(export_key, content_key);
                assert_eq!(file_keys.len(), 1);
            }
            let mut raw_changed = weak.clone();
            raw_changed.source_text = Some(format!(
                "{}\n# provenance changed\n",
                weak.source_text().unwrap_or("")
            ));
            assert_ne!(
                workspace_cache_key_at_with_config(&root, &weak)?.config_hash,
                workspace_cache_key_at_with_config(&root, &raw_changed)?.config_hash
            );
        }
        Ok(())
    }

    // ---- streaming workspace state (issue #4996) ----------------------
    //
    // Production inventory folds content identity incrementally and builds
    // file facts from bounded on-demand reads. These tests pin the
    // streaming path to the legacy retain-everything oracle on the same
    // fixture: identical hash, identical cache key, identical index, and
    // identical seam identities/order.

    fn streaming_probe_fixture(root: &Path) -> Result<Vec<(PathBuf, Vec<u8>)>, String> {
        write_file(
            &root.join("src/lib.rs"),
            "pub fn check(value: i32) -> bool { value > 0 }\n",
        )?;
        write_file(
            &root.join("src/other.rs"),
            "pub fn other(flag: bool) -> i32 { if flag { 1 } else { 0 } }\n",
        )?;
        write_file(
            &root.join("tests/basic.rs"),
            "#[test]\nfn basic() {\n    assert!(crate::check(1));\n}\n",
        )?;
        // Enough production files to cross the 64-file parse-batch
        // boundary, so the streaming path must drain several chunks. Each
        // carries ~10 KiB of comment so the corpus (~2 MiB) is much larger
        // than one batch, which the live-byte bound below relies on.
        let padding = "x".repeat(10 * 1024);
        for i in 0..200 {
            write_file(
                &root.join(format!("src/gen_{i:03}.rs")),
                &format!("/*{padding}*/\npub fn gen_{i}(value: i32) -> bool {{ value > {i} }}\n"),
            )?;
        }
        // Raw non-UTF-8 bytes in a comment: a stream that lossily
        // normalized its reads would lose this file's disclosure and its
        // raw-content cache key, which the whole-index comparison catches.
        std::fs::write(
            root.join("src/latin1.rs"),
            b"// caf\xe9 \xff\xfe\npub fn latin(value: i32) -> bool { value < 0 }\n",
        )
        .map_err(|err| format!("write latin1 fixture: {err}"))?;
        // Legacy oracle load in reverse discovery order: the hash must not
        // depend on enumeration order.
        let discovered = workspace::discover_rust_files(root)?;
        let mut reversed = discovered;
        reversed.reverse();
        let mut loaded = Vec::with_capacity(reversed.len());
        for rel in reversed {
            let bytes = std::fs::read(root.join(&rel))
                .map_err(|err| format!("read oracle {}: {err}", rel.display()))?;
            loaded.push((rel, bytes));
        }
        Ok(loaded)
    }

    #[test]
    fn streaming_collect_matches_legacy_hash_key_and_order() -> Result<(), String> {
        let _seam_limit_mutators = hold_seam_limit_mutators();
        let root = make_tempdir("stream-collect-oracle")?;
        let loaded = streaming_probe_fixture(&root)?;
        let config = RiprConfig::default();

        let legacy_hash = super::super::seam_cache::files_content_hash(&loaded);
        let state = collect_workspace_state(&root, &config)?;
        // Compile-time bound (issue #4996 acceptance): the state retains
        // sorted paths only — reintroducing a `Vec<u8>` corpus breaks
        // this build.
        let _: &Vec<PathBuf> = &state.files;
        if state.files_content_hash != legacy_hash {
            return Err(format!(
                "streaming hash {} must equal legacy hash {legacy_hash}",
                state.files_content_hash
            ));
        }
        if state.files.windows(2).any(|pair| pair[0] > pair[1]) {
            return Err("streaming state must retain paths in sorted order".into());
        }

        // Reverse-order input must fold to the same paths and hash.
        let reversed_paths: Vec<PathBuf> =
            loaded.iter().map(|(path, _)| path.clone()).rev().collect();
        let restated = collect_workspace_state_from_files(&root, &config, reversed_paths)?;
        if restated.files != state.files || restated.files_content_hash != legacy_hash {
            return Err("collect must be independent of input enumeration order".into());
        }

        // The streaming key must equal the legacy snapshot key field for
        // field, so warm cache entries stay authoritative across the cutover.
        let cfg_features = std::env::var("RIPR_CFG_FEATURES").ok();
        let config_identity = classified_config_identity(&config);
        let legacy_key = super::super::seam_cache::WorkspaceState {
            workspace_root: &root,
            files: &loaded,
            cfg_features: cfg_features.as_deref(),
            config_text: Some(&config_identity),
            test_intent_text: None,
            suppressions_text: None,
        }
        .cache_key();
        if state.cache_key() != legacy_key {
            return Err("streaming cache key must equal the legacy snapshot key".into());
        }

        // A changed byte must change the aggregate identity.
        write_file(
            &root.join("src/lib.rs"),
            "pub fn check(value: i32) -> bool { value >= 0 }\n",
        )?;
        let changed = collect_workspace_state(&root, &config)?;
        if changed.files_content_hash == legacy_hash {
            return Err("changed source bytes must change files_content_hash".into());
        }
        if changed.cache_key() == legacy_key {
            return Err("changed source bytes must invalidate the workspace cache key".into());
        }

        let _ = std::fs::remove_dir_all(&root);
        Ok(())
    }

    /// #8643: the single-pass build used on the gated fingerprint-miss
    /// path (and by the no-cache-load entry points) folds the identical
    /// `files_content_hash` (and therefore the identical cache key) as
    /// the legacy two-pass collect, on a multi-file fixture and
    /// independent of input enumeration order, with zero hash-pass
    /// reads of its own.
    #[test]
    fn single_pass_build_matches_legacy_hash_key_and_order() -> Result<(), String> {
        let root = make_tempdir("single-pass-oracle")?;
        let loaded = streaming_probe_fixture(&root)?;
        let config = RiprConfig::default();

        let legacy_hash = super::super::seam_cache::files_content_hash(&loaded);
        let reversed_paths: Vec<PathBuf> =
            loaded.iter().map(|(path, _)| path.clone()).rev().collect();
        let mut state = workspace_state_from_paths(&root, &config, reversed_paths);
        let (built, hash_reads) =
            super::hash_pass_source_reads::observe(|| state.build_index_single_pass(&config));
        let _cached = built?;
        if hash_reads != 0 {
            return Err(format!(
                "single-pass build must not run the hashing pass, got {hash_reads} reads"
            ));
        }
        if state.files_content_hash != legacy_hash {
            return Err(format!(
                "single-pass hash {} must equal legacy hash {legacy_hash}",
                state.files_content_hash
            ));
        }
        let collected = collect_workspace_state(&root, &config)?;
        if state.files != collected.files || state.cache_key() != collected.cache_key() {
            return Err("single-pass state must match the collected state and key".into());
        }

        let _ = std::fs::remove_dir_all(&root);
        Ok(())
    }

    #[test]
    fn streaming_index_build_matches_loaded_oracle() -> Result<(), String> {
        let root = make_tempdir("stream-index-oracle")?;
        let loaded = streaming_probe_fixture(&root)?;
        let paths: Vec<PathBuf> = loaded.iter().map(|(path, _)| path.clone()).collect();

        // Streaming first, so it runs cold (misses, parses, stores); the
        // legacy oracle then runs warm against the same file-fact entries.
        let streamed =
            rust_index::build_index_from_paths_with_cache_and_test_harnesses(&root, &paths, &[])?;
        if streamed.file_fact_cache.misses != paths.len() || streamed.file_fact_cache.hits != 0 {
            return Err(format!(
                "streaming cold build must miss every file, got {} misses {} hits over {} files",
                streamed.file_fact_cache.misses,
                streamed.file_fact_cache.hits,
                paths.len()
            ));
        }
        let legacy = rust_index::build_index_from_loaded_files_with_cache_and_test_harnesses(
            &root,
            &loaded,
            &[],
        )?;
        if legacy.file_fact_cache.hits != paths.len() {
            return Err(format!(
                "legacy build after streaming must hit every file fact, got {} hits over {} files",
                legacy.file_fact_cache.hits,
                paths.len()
            ));
        }
        let latin1 = PathBuf::from("src/latin1.rs");
        if !legacy.index.non_utf8_sources.contains(&latin1) {
            return Err("probe fixture must contain a non-UTF-8 source".into());
        }
        // Whole-index equality, not counts: the serialized index carries
        // every file fact, include, authority, package name and non-UTF-8
        // disclosure.
        let streamed_json =
            serde_json::to_string(&streamed.index).map_err(|err| err.to_string())?;
        let legacy_json = serde_json::to_string(&legacy.index).map_err(|err| err.to_string())?;
        if streamed_json != legacy_json {
            return Err(format!(
                "streaming index must match legacy oracle: {} vs {} files, {} vs {} functions",
                streamed.index.files().len(),
                legacy.index.files().len(),
                streamed.index.functions().len(),
                legacy.index.functions().len(),
            ));
        }

        let config = RiprConfig::default();
        let state = collect_workspace_state(&root, &config)?;
        let production = production_files_from_state_with_role(&state, &config);
        if production.is_empty() {
            return Err("probe fixture must yield production files".into());
        }
        let streamed_seams = inventory_seams_from_index(&production, &streamed.index);
        let legacy_seams = inventory_seams_from_index(&production, &legacy.index);
        if streamed_seams != legacy_seams {
            return Err("streaming seam identities and order must match the legacy oracle".into());
        }
        if streamed_seams.is_empty() {
            return Err("probe fixture must yield at least one seam".into());
        }

        let _ = std::fs::remove_dir_all(&root);
        Ok(())
    }

    /// #8547: an unchanged BOM-prefixed or lossy-decoded file is current
    /// for reuse (the stored source is decoded text, not raw bytes), so
    /// reuse performs no fact-cache lookup for it.
    #[test]
    fn reuse_treats_unchanged_bom_and_lossy_files_as_current() -> Result<(), String> {
        let root = make_tempdir("reuse-bom-current")?;
        write_file(
            &root.join("Cargo.toml"),
            "[package]\nname = \"reusebom\"\nversion = \"0.1.0\"\nedition = \"2021\"\n",
        )?;
        let mut bom = b"\xEF\xBB\xBF".to_vec();
        bom.extend_from_slice(b"pub fn a() -> i32 { 1 }\n");
        let lossy = b"pub fn b() -> i32 { 2 }\n// \xFF\n".to_vec();
        let files = vec![
            (PathBuf::from("src/lib.rs"), bom),
            (PathBuf::from("src/b.rs"), lossy),
        ];
        let core = rust_index::build_analysis_index_from_loaded_files(&root, &files, &[])?;
        let before = core.file_fact_cache.hits + core.file_fact_cache.misses;
        let reused = rust_index::reuse_cached_index_with_loaded_files(core, &root, &files, &[])?;
        let after = reused.file_fact_cache.hits + reused.file_fact_cache.misses;
        let _ = std::fs::remove_dir_all(&root);
        if before != after {
            return Err(format!(
                "unchanged BOM/lossy files must not be re-looked-up on reuse ({before} -> {after})"
            ));
        }
        Ok(())
    }

    /// #8547: extending the admission probe's core index with the
    /// admitted extras must produce the same index facts (and therefore
    /// the same seams) as one fresh build over the whole file set, and
    /// reusing it with an unchanged file list must be a no-op.
    #[test]
    fn reused_core_index_matches_fresh_main_build() -> Result<(), String> {
        let root = make_tempdir("reuse-core-index")?;
        write_file(
            &root.join("Cargo.toml"),
            "[package]\nname = \"reuse8547\"\nversion = \"0.1.0\"\nedition = \"2021\"\n",
        )?;
        write_file(
            &root.join("src/lib.rs"),
            "pub mod other;\n\n/// ```\n/// assert_eq!(200 / 10, 20);\n/// ```\npub fn discount(total: i32) -> i32 {\n    if total >= 100 { total / 10 } else { 0 }\n}\n\nfn check_discount() -> bool {\n    discount(200) == 20\n}\n\n#[cfg(test)]\nmod tests {\n    use super::*;\n\n    fn check_discount_helper(total: i32) {\n        assert_eq!(discount(total), 20);\n    }\n\n    #[test]\n    fn high_total_gets_discount() {\n        assert_eq!(discount(200), 20);\n    }\n\n    #[test]\n    fn high_total_uses_helper() {\n        check_discount_helper(200);\n    }\n}\n",
        )?;
        write_file(
            &root.join("src/other.rs"),
            "pub fn shipping(total: i32) -> i32 {\n    if total >= 50 { 0 } else { 5 }\n}\n\n#[cfg(test)]\nmod tests {\n    use super::*;\n\n    #[test]\n    fn shipping_is_free_over_threshold() {\n        assert_eq!(shipping(60), 0);\n    }\n}\n",
        )?;
        write_file(
            &root.join("tests/it.rs"),
            "use reuse8547::discount;\n\n#[test]\nfn discount_from_integration() {\n    assert_eq!(discount(50), 0);\n}\n",
        )?;
        let loaded = |paths: &[&str]| -> Vec<(PathBuf, Vec<u8>)> {
            paths
                .iter()
                .map(|path| {
                    (
                        PathBuf::from(path),
                        std::fs::read(root.join(path)).unwrap_or_default(),
                    )
                })
                .collect()
        };
        let core_files = loaded(&["src/lib.rs", "src/other.rs"]);
        let all_files = loaded(&["src/lib.rs", "src/other.rs", "tests/it.rs"]);

        let core = rust_index::build_analysis_index_from_loaded_files(&root, &core_files, &[])?;
        let reused =
            rust_index::reuse_cached_index_with_loaded_files(core, &root, &all_files, &[])?;
        let fresh = rust_index::build_analysis_index_from_loaded_files(&root, &all_files, &[])?;

        // Full facts, not name lists: calls and assertions are where
        // helper credit and stale flat memberships would inflate or
        // duplicate evidence.
        let facts_of = |index: &RustIndex| {
            let mut tests: Vec<crate::analysis::facts::TestFact> =
                index.tests().iter().cloned().collect();
            tests.sort_by(|left, right| {
                left.file
                    .cmp(&right.file)
                    .then(left.start_line.cmp(&right.start_line))
                    .then(left.name.cmp(&right.name))
            });
            let mut functions: Vec<crate::analysis::facts::FunctionFact> =
                index.functions().iter().cloned().collect();
            functions.sort_by(|left, right| {
                left.file
                    .cmp(&right.file)
                    .then(left.start_line.cmp(&right.start_line))
                    .then(left.name.cmp(&right.name))
            });
            (tests, functions)
        };
        if facts_of(&reused.index) != facts_of(&fresh.index) {
            return Err(
                "reused core index must carry the fresh build's full test/function facts".into(),
            );
        }
        // The helper-credited test must carry the helper's call and
        // assertion exactly once in both builds.
        for (label, index) in [("reused", &reused.index), ("fresh", &fresh.index)] {
            let helper_test = index
                .tests()
                .iter()
                .find(|test| test.name == "high_total_uses_helper")
                .ok_or("reuse fixture must index the helper-credited test")?;
            let credited_calls = helper_test
                .calls
                .iter()
                .filter(|call| call.name == "discount")
                .count();
            if credited_calls != 1 || helper_test.assertions.len() != 1 {
                return Err(format!(
                    "{label} helper-credited test must carry one credited call and assertion, got {credited_calls} calls and {} assertions",
                    helper_test.assertions.len()
                ));
            }
        }
        let production = vec![PathBuf::from("src/lib.rs"), PathBuf::from("src/other.rs")];
        let reused_seams = inventory_seams_from_index(&production, &reused.index);
        let fresh_seams = inventory_seams_from_index(&production, &fresh.index);
        if reused_seams != fresh_seams {
            return Err("reused core index must yield the fresh build's seams".into());
        }
        if reused_seams.is_empty() {
            return Err("reuse fixture must yield at least one seam".into());
        }
        // Dropped file: a core file absent from the main list must
        // disappear from the flat test/function views, not survive as
        // related-test evidence.
        let dropped_core =
            rust_index::build_analysis_index_from_loaded_files(&root, &all_files, &[])?;
        let dropped_target = loaded(&["src/lib.rs", "src/other.rs"]);
        let dropped_reused = rust_index::reuse_cached_index_with_loaded_files(
            dropped_core,
            &root,
            &dropped_target,
            &[],
        )?;
        let dropped_fresh =
            rust_index::build_analysis_index_from_loaded_files(&root, &dropped_target, &[])?;
        if facts_of(&dropped_reused.index) != facts_of(&dropped_fresh.index) {
            return Err("dropped-file reuse must carry the fresh build's full facts".into());
        }
        if dropped_reused
            .index
            .tests()
            .iter()
            .any(|test| test.name == "discount_from_integration")
            || dropped_reused
                .index
                .files()
                .get(&PathBuf::from("tests/it.rs"))
                .is_some()
        {
            return Err("dropped file must disappear from tests() and files()".into());
        }
        // Changed file: the main list carries new bytes for a core file;
        // its old facts must be replaced, not duplicated next to the new
        // ones in the flat views.
        let changed_core =
            rust_index::build_analysis_index_from_loaded_files(&root, &core_files, &[])?;
        let changed_lib_text = std::fs::read_to_string(root.join("src/lib.rs"))
            .map_err(|err| err.to_string())?
            .replace("total >= 100", "total >= 90");
        if !changed_lib_text.contains("total >= 90") {
            return Err("changed-file fixture must contain the discount threshold".into());
        }
        let changed_lib = changed_lib_text.into_bytes();
        let changed_files: Vec<(PathBuf, Vec<u8>)> = core_files
            .iter()
            .map(|(path, bytes)| {
                if path == &PathBuf::from("src/lib.rs") {
                    (path.clone(), changed_lib.clone())
                } else {
                    (path.clone(), bytes.clone())
                }
            })
            .collect();
        let changed_reused = rust_index::reuse_cached_index_with_loaded_files(
            changed_core,
            &root,
            &changed_files,
            &[],
        )?;
        let changed_fresh =
            rust_index::build_analysis_index_from_loaded_files(&root, &changed_files, &[])?;
        if facts_of(&changed_reused.index) != facts_of(&changed_fresh.index) {
            return Err("changed-file reuse must carry the fresh build's full facts".into());
        }
        let lib_test_names: Vec<&str> = changed_reused
            .index
            .tests()
            .iter()
            .filter(|test| test.file.as_path() == Path::new("src/lib.rs"))
            .map(|test| test.name.as_str())
            .collect();
        let mut deduped = lib_test_names.clone();
        deduped.sort_unstable();
        deduped.dedup();
        if lib_test_names.len() != deduped.len() {
            return Err(format!(
                "changed file must not duplicate its tests in tests(): {lib_test_names:?}"
            ));
        }
        // An unchanged file list reuses the built index untouched: no
        // file is re-parsed, re-decoded, or dropped.
        let file_count = reused.index.files().len();
        let again =
            rust_index::reuse_cached_index_with_loaded_files(reused, &root, &all_files, &[])?;
        if again.index.files().len() != file_count {
            return Err("unchanged reuse must keep every indexed file".into());
        }
        let _ = std::fs::remove_dir_all(&root);
        Ok(())
    }

    /// Builds a core index over `core`, reuses it for `target`, and requires
    /// the whole serialized index to equal a fresh build over `target` (#8547).
    fn reuse_equals_fresh(
        root: &Path,
        core: &[(PathBuf, Vec<u8>)],
        target: &[(PathBuf, Vec<u8>)],
    ) -> Result<(RustIndex, RustIndex), String> {
        let core_index = rust_index::build_analysis_index_from_loaded_files(root, core, &[])?;
        let reused =
            rust_index::reuse_cached_index_with_loaded_files(core_index, root, target, &[])?;
        let fresh = rust_index::build_analysis_index_from_loaded_files(root, target, &[])?;
        let reused_json = serde_json::to_string(&reused.index).map_err(|err| err.to_string())?;
        let fresh_json = serde_json::to_string(&fresh.index).map_err(|err| err.to_string())?;
        if reused_json != fresh_json {
            return Err("reused index must serialize identically to a fresh build".into());
        }
        Ok((reused.index, fresh.index))
    }

    fn reuse_fixture_root(name: &str, files: &[(&str, &str)]) -> Result<PathBuf, String> {
        let root = make_tempdir(name)?;
        write_file(
            &root.join("Cargo.toml"),
            "[package]\nname = \"reusefix\"\nversion = \"0.1.0\"\nedition = \"2021\"\n",
        )?;
        for (path, text) in files {
            write_file(&root.join(path), text)?;
        }
        Ok(root)
    }

    fn bytes_of(files: &[(&str, &str)]) -> Vec<(PathBuf, Vec<u8>)> {
        files
            .iter()
            .map(|(path, text)| (PathBuf::from(path), text.as_bytes().to_vec()))
            .collect()
    }

    /// A changed parent that deletes `#[cfg(test)] mod child;` must not leave
    /// the child's composed test role or module provenance behind.
    #[test]
    fn reuse_of_changed_parent_deleting_mod_declaration_matches_fresh() -> Result<(), String> {
        let before = [
            (
                "src/lib.rs",
                "#[cfg(test)]\nmod child;\npub fn top() -> i32 { 1 }\n",
            ),
            ("src/child.rs", "pub fn helper() -> i32 { 2 }\n"),
        ];
        let after = [
            ("src/lib.rs", "pub fn top() -> i32 { 1 }\n"),
            ("src/child.rs", "pub fn helper() -> i32 { 2 }\n"),
        ];
        let root = reuse_fixture_root("reuse-mod-delete", &before)?;
        let result = reuse_equals_fresh(&root, &bytes_of(&before), &bytes_of(&after));
        let _ = std::fs::remove_dir_all(&root);
        let (reused, _) = result?;
        let child = reused
            .files()
            .get(&PathBuf::from("src/child.rs"))
            .ok_or("child must stay indexed")?;
        if !child.role_provenance.edges.is_empty() {
            return Err("deleted `mod child;` must leave no module edge on the child".into());
        }
        Ok(())
    }

    /// Removing an `include!` from a changed file must drop the include
    /// parent/target state it produced.
    #[test]
    fn reuse_of_changed_file_removing_include_matches_fresh() -> Result<(), String> {
        let before = [
            (
                "src/lib.rs",
                "include!(\"frag.rs\");\npub fn top() -> i32 { 1 }\n",
            ),
            ("src/frag.rs", "pub fn fragment() -> i32 { 2 }\n"),
        ];
        let after = [
            ("src/lib.rs", "pub fn top() -> i32 { 1 }\n"),
            ("src/frag.rs", "pub fn fragment() -> i32 { 2 }\n"),
        ];
        let root = reuse_fixture_root("reuse-include-remove", &before)?;
        let core = bytes_of(&before);
        let core_index = rust_index::build_analysis_index_from_loaded_files(&root, &core, &[])?;
        if core_index.index.include_parents.is_empty() {
            let _ = std::fs::remove_dir_all(&root);
            return Err("fixture must produce an include parent".into());
        }
        let result = reuse_equals_fresh(&root, &core, &bytes_of(&after));
        let _ = std::fs::remove_dir_all(&root);
        let (reused, _) = result?;
        if !reused.include_parents.is_empty() {
            return Err("removed `include!` must leave no include parent".into());
        }
        Ok(())
    }

    /// An addition with an unknown `#[path]` target makes module composition
    /// unknowable, so a retained file's `outside_module_tree` claim must be
    /// withdrawn exactly as a fresh build does.
    #[test]
    fn reuse_with_added_unknown_path_target_matches_fresh() -> Result<(), String> {
        let core_src = [
            ("src/lib.rs", "pub fn top() -> i32 { 1 }\n"),
            ("src/orphan.rs", "pub fn orphan() -> i32 { 2 }\n"),
        ];
        let extra = (
            "src/extra.rs",
            "#[cfg(test)]\n#[cfg_attr(\u{e9}, path = \"alternate.rs\")]\nmod imp;\n",
        );
        let target_src = [core_src[0], core_src[1], extra];
        let root = reuse_fixture_root("reuse-unknown-path", &core_src)?;
        let core = bytes_of(&core_src);
        let core_index = rust_index::build_analysis_index_from_loaded_files(&root, &core, &[])?;
        let orphan = PathBuf::from("src/orphan.rs");
        let outside = |index: &RustIndex| {
            index
                .files()
                .get(&orphan)
                .is_some_and(|facts| facts.role_provenance.outside_module_tree)
        };
        if !outside(&core_index.index) {
            let _ = std::fs::remove_dir_all(&root);
            return Err("fixture must start with the orphan outside the module tree".into());
        }
        let result = reuse_equals_fresh(&root, &core, &bytes_of(&target_src));
        let _ = std::fs::remove_dir_all(&root);
        let (reused, fresh) = result?;
        if outside(&fresh) || outside(&reused) {
            return Err("an unknown `#[path]` target must withdraw the unlinked claim".into());
        }
        Ok(())
    }

    /// #14962: a `[lib] test = false` library withholds its module tree's
    /// unit tests, and a `src/main.rs` written later that declares the same
    /// module compiles it into a bin `cargo test` runs. The core is built
    /// before the bin exists on disk (the mount scan reads the disk); reusing
    /// it once the bin is written must revive the tests exactly as a fresh
    /// build does, as #12947 requires for a revived outside-tree file.
    #[test]
    fn reuse_reviving_cargo_test_skipped_tests_matches_fresh() -> Result<(), String> {
        let util = "pub fn f(a: i32) -> i32 { a + 2 }\n\n#[cfg(test)]\nmod tests {\n    use super::*;\n    #[test]\n    fn t() { assert_eq!(f(5), 7); }\n}\n";
        let core_src = [("src/lib.rs", "pub mod util;\n"), ("src/util.rs", util)];
        let main = ("src/main.rs", "mod util;\nfn main() {}\n");
        let target_src = [core_src[0], core_src[1], main];
        let root = reuse_fixture_root("reuse-cargo-test-skipped", &core_src)?;
        let util_tests = |index: &RustIndex| {
            index
                .files()
                .get(Path::new("src/util.rs"))
                .map_or(0, |facts| facts.tests.len())
        };
        // (core tests, core withheld), (reused tests, fresh tests)
        type Observed = ((usize, bool), (usize, usize));
        let run = || -> Result<Observed, String> {
            write_file(
                &root.join("Cargo.toml"),
                "[package]\nname = \"reusefix\"\nversion = \"0.1.0\"\nedition = \"2021\"\n\n[workspace]\n\n[lib]\ntest = false\n",
            )?;
            let core = bytes_of(&core_src);
            let core_index = rust_index::build_analysis_index_from_loaded_files(&root, &core, &[])?;
            let premise = (
                util_tests(&core_index.index),
                core_index
                    .index
                    .cargo_test_skipped_files
                    .contains(Path::new("src/util.rs")),
            );
            write_file(&root.join(main.0), main.1)?;
            let target = bytes_of(&target_src);
            let reused =
                rust_index::reuse_cached_index_with_loaded_files(core_index, &root, &target, &[])?;
            let fresh = rust_index::build_analysis_index_from_loaded_files(&root, &target, &[])?;
            let reused_json =
                serde_json::to_string(&reused.index).map_err(|err| err.to_string())?;
            let fresh_json = serde_json::to_string(&fresh.index).map_err(|err| err.to_string())?;
            if reused_json != fresh_json {
                return Err("reused index must serialize identically to a fresh build".into());
            }
            Ok((
                premise,
                (util_tests(&reused.index), util_tests(&fresh.index)),
            ))
        };
        let result = run();
        let _ = std::fs::remove_dir_all(&root);
        let (premise, revived) = result?;
        if premise != (0, true) {
            return Err("fixture must start with the library's unit tests withheld".into());
        }
        if revived != (1, 1) {
            return Err("a tested bin compiling the module must revive its test".into());
        }
        Ok(())
    }

    /// #12947: same-run reuse keeps the extension path for an added file
    /// with an `include!` directive or text whenever the retained files'
    /// include view (parents and target membership) is unchanged, and the
    /// extension then serializes identically to a fresh build. Each row also
    /// pins which path ran: a fresh build re-parses every file into a new
    /// allocation, so only the extension keeps the core's parsed file. The
    /// refused rows (an added second parent, in any spacing; a retained file
    /// gaining an include parent; a new limitation or module edge that
    /// withdraws a withheld file's outside-module-tree claim) must fall back
    /// and still equal a fresh build.
    #[test]
    fn same_run_reuse_extends_past_stable_includes_and_matches_fresh() -> Result<(), String> {
        let lib = (
            "src/lib.rs",
            "include!(\"frag.rs\");\npub fn top() -> i32 { 1 }\n",
        );
        let frag = ("src/frag.rs", "pub fn fragment() -> i32 { 2 }\n");
        let orphan = (
            "src/orphan.rs",
            "pub fn orphan() -> i32 { 3 }\n#[test]\nfn orphan_test() { assert_eq!(orphan(), 3); }\n",
        );
        let other = (
            "src/other.rs",
            "include!(\"late.rs\");\npub fn other() -> i32 { 4 }\n",
        );
        let late = ("src/late.rs", "pub fn late() -> i32 { 5 }\n");
        let other_chain = (
            "src/other_chain.rs",
            "include!(\"chain.rs\");\npub fn other_chain() -> i32 { 6 }\n",
        );
        let chain = (
            "src/chain.rs",
            "include!(\"chain_frag.rs\");\npub fn chain() -> i32 { 7 }\n",
        );
        let chain_frag = ("src/chain_frag.rs", "pub fn chain_frag() -> i32 { 8 }\n");
        // The analyzer's own sources look like this: `include!` inside string
        // literals, comments and assertion-macro token trees.
        let mentions = (
            "tests/mentions.rs",
            "// include!(\"src/frag.rs\") is how a fragment joins a parent.\n\
             /* include!(\"src/frag.rs\"); */\n\
             #[test]\n\
             fn mentions_include_text() {\n    \
                 let text = \"include!(\\\"frag.rs\\\");\";\n    \
                 assert!(text.contains(\"include!(\"), \"{}\", stringify!(include!(\"frag.rs\")));\n    \
                 assert_eq!(reusefix::top(), 1);\n\
             }\n",
        );
        // A second parent for the core's included fragment: ambiguous.
        let real = (
            "tests/real.rs",
            "include!(\"../src/frag.rs\");\n#[test]\nfn real() { assert_eq!(fragment(), 2); }\n",
        );
        let spaced = (
            "tests/spaced.rs",
            "include /* fragment */ ! (\"../src/frag.rs\");\n#[test]\nfn spaced() { assert_eq!(fragment(), 2); }\n",
        );
        // A directive naming a target outside the index: a limitation only,
        // which also withdraws the core's outside-module-tree claim.
        let limit = (
            "tests/limit.rs",
            "include!(\"missing.rs\");\n#[test]\nfn limit() { assert_eq!(reusefix::top(), 1); }\n",
        );
        let pair = (
            "tests/pair.rs",
            "include!(\"pair_frag.rs\");\n#[test]\nfn pair() { assert_eq!(pair_frag(), 9); }\n",
        );
        let pair_frag = ("tests/pair_frag.rs", "fn pair_frag() -> i32 { 9 }\n");
        // A retained file linked by a module edge that an added file then
        // includes: it gains an include parent (and target membership) it
        // did not have when the core was composed (#13864's re-parenting
        // guard).
        let main_rs = ("src/main.rs", "mod plain;\nfn main() {}\n");
        let dynamic = (
            "src/dynamic.rs",
            "include!(concat!(\"gen\", \".rs\"));\npub fn dynamic() -> i32 { 11 }\n",
        );
        let plain = ("src/plain.rs", "pub fn plain() -> i32 { 10 }\n");
        let grab = (
            "tests/grab.rs",
            "include!(\"../src/plain.rs\");\n#[test]\nfn grab() { assert_eq!(plain(), 10); }\n",
        );
        let all = [
            lib,
            frag,
            orphan,
            other,
            late,
            other_chain,
            chain,
            chain_frag,
            mentions,
            real,
            spaced,
            limit,
            pair,
            pair_frag,
            main_rs,
            plain,
            grab,
            dynamic,
        ];
        let root = reuse_fixture_root("reuse-include-extension", &all)?;
        // A module edge from an added binary root to a file the core withheld
        // as outside the module tree: no include moves, but composition then
        // links the file, and its revived tests would come from function
        // facts, not the parser's test facts. A separate root keeps this
        // `src/main.rs` apart from the `mod plain;` one above.
        let linker = ("src/main.rs", "mod orphan;\nfn main() {}\n");
        let linked_root = match reuse_fixture_root(
            "reuse-include-extension-linked",
            &[lib, frag, orphan, linker],
        ) {
            Ok(linked_root) => linked_root,
            Err(err) => {
                let _ = std::fs::remove_dir_all(&root);
                return Err(err);
            }
        };
        let outside = |index: &RustIndex, file: &str| {
            index
                .files()
                .get(Path::new(file))
                .is_some_and(|facts| facts.role_provenance.outside_module_tree)
        };
        type Row<'a> = (
            &'a str,
            &'a Path,
            Vec<(&'a str, &'a str)>,
            Vec<(&'a str, &'a str)>,
            bool,
        );
        let rows: Vec<Row<'_>> = vec![
            (
                "text mentions only",
                root.as_path(),
                vec![lib, frag, orphan],
                vec![mentions],
                true,
            ),
            (
                "second parent",
                root.as_path(),
                vec![lib, frag, orphan],
                vec![real],
                false,
            ),
            (
                "spaced second parent",
                root.as_path(),
                vec![lib, frag, orphan],
                vec![spaced],
                false,
            ),
            // The limitation withdraws the core's outside-module-tree claim,
            // whose withheld test cannot be restored in place: fall back.
            (
                "unindexed target",
                root.as_path(),
                vec![lib, frag, orphan],
                vec![limit],
                false,
            ),
            // A new limitation that links a withheld file with no tests
            // changes nothing a fresh build keeps: extend.
            (
                "unindexed target links a withheld file without tests",
                root.as_path(),
                vec![lib, frag, plain],
                vec![limit],
                true,
            ),
            // The first unresolved include in an index without withheld
            // files moves no retained include state: extend.
            (
                "first unresolved include",
                root.as_path(),
                vec![lib, frag],
                vec![limit],
                true,
            ),
            // An index that already had an unresolved include (the
            // ripr-swarm shape) keeps the extension past another one.
            (
                "unindexed target after an unresolved include",
                root.as_path(),
                vec![lib, frag, dynamic],
                vec![limit],
                true,
            ),
            (
                "extras-only include",
                root.as_path(),
                vec![lib, frag],
                vec![pair, pair_frag],
                true,
            ),
            (
                "core includes an extra",
                root.as_path(),
                vec![lib, frag, other],
                vec![late],
                true,
            ),
            // The extras reach the merged resolution unrebased, so a chain
            // through two added files is rebased once, as a fresh build does.
            (
                "core includes an extra that includes an extra",
                root.as_path(),
                vec![lib, frag, other_chain],
                vec![chain, chain_frag],
                true,
            ),
            // A retained file gaining an include parent: fall back.
            (
                "extra includes a module-linked core file",
                root.as_path(),
                vec![lib, frag, main_rs, plain],
                vec![grab],
                false,
            ),
            // A retained withheld file linked by an added module edge: the
            // withheld-tests guard falls back.
            (
                "extra links a withheld file",
                linked_root.as_path(),
                vec![lib, frag, orphan],
                vec![linker],
                false,
            ),
        ];
        let result = (|| -> Result<(), String> {
            for (label, root, core_src, extra_src, extends) in rows {
                // The withheld file a row revives: outside in the core, linked
                // after the merge.
                let withheld = match label {
                    "unindexed target" | "extra links a withheld file" => Some(orphan.0),
                    "unindexed target links a withheld file without tests" => Some(plain.0),
                    _ => None,
                };
                let core = bytes_of(&core_src);
                let target_src = core_src
                    .iter()
                    .chain(&extra_src)
                    .copied()
                    .collect::<Vec<_>>();
                let target = bytes_of(&target_src);
                let core_index =
                    rust_index::build_analysis_index_from_loaded_files(root, &core, &[])?;
                if core_index.index.include_parents.is_empty() {
                    return Err(format!("{label}: the core must resolve an include parent"));
                }
                if withheld.is_some_and(|file| !outside(&core_index.index, file)) {
                    return Err(format!(
                        "{label}: the core must start with the withheld file outside"
                    ));
                }
                let lib_source = |index: &RustIndex| {
                    index
                        .files()
                        .get(Path::new(lib.0))
                        .map(|file| std::sync::Arc::clone(&file.source))
                        .ok_or(format!("{label}: src/lib.rs must be indexed"))
                };
                let core_source = lib_source(&core_index.index)?;
                let reused = rust_index::reuse_cached_index_in_run(core_index, root, &target, &[])?;
                if std::sync::Arc::ptr_eq(&core_source, &lib_source(&reused.index)?) != extends {
                    return Err(format!("{label}: extension path taken must be {extends}"));
                }
                if extra_src
                    .iter()
                    .any(|(path, _)| reused.index.files().get(Path::new(path)).is_none())
                {
                    return Err(format!("{label}: every added file must be indexed"));
                }
                let fresh = rust_index::build_analysis_index_from_loaded_files(root, &target, &[])?;
                let reused_json =
                    serde_json::to_string(&reused.index).map_err(|err| err.to_string())?;
                let fresh_json =
                    serde_json::to_string(&fresh.index).map_err(|err| err.to_string())?;
                if reused_json != fresh_json {
                    return Err(format!(
                        "{label}: same-run reuse must serialize identically to a fresh build"
                    ));
                }
                if reused.files_content_hash != fresh.files_content_hash {
                    return Err(format!("{label}: content hash must match a fresh build"));
                }
                if withheld.is_some_and(|file| outside(&reused.index, file)) {
                    return Err(format!(
                        "{label}: the added file must withdraw the outside claim"
                    ));
                }
            }
            Ok(())
        })();
        let _ = std::fs::remove_dir_all(&root);
        let _ = std::fs::remove_dir_all(&linked_root);
        result
    }

    /// A changed file differing from the indexed one only by a BOM is
    /// current: no re-parse, no fact-cache lookup, index untouched.
    #[test]
    fn reuse_treats_bom_only_changed_file_as_current() -> Result<(), String> {
        let text = "pub fn a() -> i32 { 1 }\n";
        let root = reuse_fixture_root("reuse-bom-only", &[("src/lib.rs", text)])?;
        let plain = vec![(PathBuf::from("src/lib.rs"), text.as_bytes().to_vec())];
        let mut with_bom = b"\xEF\xBB\xBF".to_vec();
        with_bom.extend_from_slice(text.as_bytes());
        let bom = vec![(PathBuf::from("src/lib.rs"), with_bom)];
        let core = rust_index::build_analysis_index_from_loaded_files(&root, &plain, &[])?;
        let before = core.file_fact_cache.hits + core.file_fact_cache.misses;
        let reused = rust_index::reuse_cached_index_with_loaded_files(core, &root, &bom, &[])?;
        let after = reused.file_fact_cache.hits + reused.file_fact_cache.misses;
        let _ = std::fs::remove_dir_all(&root);
        if before != after {
            return Err(format!(
                "BOM-only difference must not re-parse ({before} -> {after})"
            ));
        }
        Ok(())
    }

    /// #8547: one shared bounded seam index serves both check routes:
    /// classification populates it once, and the seam-shape consumer
    /// reuses it instead of building a second index, with results
    /// identical to the unshared builders.
    #[test]
    fn shared_file_seam_index_serves_both_route_consumers() -> Result<(), String> {
        let root = make_tempdir("shared-seam-index")?;
        write_file(
            &root.join("Cargo.toml"),
            "[package]\nname = \"shared8547\"\nversion = \"0.1.0\"\nedition = \"2021\"\n",
        )?;
        write_file(
            &root.join("src/lib.rs"),
            "pub fn discount(total: i32) -> i32 {\n    if total >= 100 { total / 10 } else { 0 }\n}\n",
        )?;
        write_file(
            &root.join("tests/it.rs"),
            "use shared8547::discount;\n\n#[test]\nfn discount_from_integration() {\n    assert_eq!(discount(50), 0);\n}\n",
        )?;
        let config = RiprConfig::default();
        let lib = PathBuf::from("src/lib.rs");
        let evidence = vec![PathBuf::from("tests/it.rs")];

        let mut shared: Option<FileSeamIndex> = None;
        let classified_shared = classify_seams_in_file_with_shared_index(
            &root,
            &config,
            &lib,
            &evidence,
            &mut shared,
            None,
        )?;
        if shared
            .as_ref()
            .is_none_or(|index| !index.covers(&[lib.clone(), evidence[0].clone()]))
        {
            return Err("classification must populate the shared seam index".into());
        }
        let seams_shared = scoped_file_seams(&root, &config, &lib, &mut shared)?;

        let classified_fresh = classify_seams_in_file_with_shared_index(
            &root, &config, &lib, &evidence, &mut None, None,
        )?;
        let seams_fresh = scoped_file_seams(&root, &config, &lib, &mut None)?;

        if seams_shared != seams_fresh || seams_shared.is_empty() {
            return Err("shared seam shapes must match the unshared builder".into());
        }
        let classified_ids = |classified: &[ClassifiedSeam]| {
            classified
                .iter()
                .map(|entry| format!("{}:{:?}", entry.seam.id().as_str(), entry.class))
                .collect::<Vec<_>>()
        };
        if classified_ids(&classified_shared) != classified_ids(&classified_fresh) {
            return Err("shared classification must match the unshared builder".into());
        }
        let _ = std::fs::remove_dir_all(&root);
        Ok(())
    }

    /// #3862: one canonical-gap rerun prepares the Rust workspace once and
    /// evaluates each scope independently with identical classified results.
    #[test]
    fn diff_scoped_shared_preparation_serves_two_rust_scopes_once() -> Result<(), String> {
        let _seam_limit_mutators = hold_seam_limit_mutators();
        let root = make_tempdir("3862-shared-prep")?;
        write_file(
            &root.join("Cargo.toml"),
            "[package]\nname = \"gap3862\"\nversion = \"0.1.0\"\nedition = \"2021\"\n",
        )?;
        write_file(
            &root.join("src/lib.rs"),
            "pub fn discount(total: i32) -> i32 {\n    if total >= 100 { total / 10 } else { 0 }\n}\n",
        )?;
        write_file(
            &root.join("src/fees.rs"),
            "pub fn fee(total: i32) -> i32 { total + 1 }\n",
        )?;
        write_file(
            &root.join("tests/it.rs"),
            "use gap3862::{discount, fee};\n\n#[test]\nfn integration() {\n    assert_eq!(discount(200), 20);\n    assert_eq!(fee(1), 2);\n}\n",
        )?;
        let config = RiprConfig::default();
        let scope_a = (PathBuf::from("src/lib.rs"), vec!["discount".to_string()]);
        let scope_b = (PathBuf::from("src/fees.rs"), vec!["fee".to_string()]);
        let seam_ids = |inventory: &ScopedClassifiedSeamInventory| {
            inventory
                .classified
                .iter()
                .map(|entry| entry.seam.id().as_str().to_string())
                .collect::<BTreeSet<_>>()
        };
        let legacy_a = inventory_diff_scoped_classified_seams_at_with_config(
            &root,
            &config,
            std::slice::from_ref(&scope_a.0),
            &scope_a.1,
        )?;
        let legacy_b = inventory_diff_scoped_classified_seams_at_with_config(
            &root,
            &config,
            std::slice::from_ref(&scope_b.0),
            &scope_b.1,
        )?;
        let (_, legacy_preparations) = diff_scoped_preparation_probe::observe(|| {
            let _ = inventory_diff_scoped_classified_seams_at_with_config(
                &root,
                &config,
                std::slice::from_ref(&scope_a.0),
                &scope_a.1,
            );
            let _ = inventory_diff_scoped_classified_seams_at_with_config(
                &root,
                &config,
                std::slice::from_ref(&scope_b.0),
                &scope_b.1,
            );
        });
        let (shared_result, shared_preparations): (
            Result<(ScopedClassifiedSeamInventory, ScopedClassifiedSeamInventory), String>,
            usize,
        ) = diff_scoped_preparation_probe::observe(|| {
            let prepared = prepare_diff_scoped_classified_workspace(&root, &config, None)?;
            let shared_a = evaluate_diff_scoped_classified_seams_from_prepared(
                &prepared,
                PreparedDiffScopedEvaluationInput::canonical_gap_rerun_scope(
                    std::slice::from_ref(&scope_a.0),
                    &scope_a.1,
                    Vec::new(),
                    DiffScopedCacheStatsAttribution::Preparation,
                ),
            )?;
            let shared_b = evaluate_diff_scoped_classified_seams_from_prepared(
                &prepared,
                PreparedDiffScopedEvaluationInput::canonical_gap_rerun_scope(
                    std::slice::from_ref(&scope_b.0),
                    &scope_b.1,
                    Vec::new(),
                    DiffScopedCacheStatsAttribution::Omit,
                ),
            )?;
            Ok((shared_a, shared_b))
        });
        let (shared_a, shared_b) = shared_result?;
        if legacy_preparations != 2 {
            return Err(format!(
                "per-scope inventory must prepare twice before repair, got {legacy_preparations}"
            ));
        }
        if shared_preparations != 1 {
            return Err(format!(
                "shared preparation must run once for two scopes, got {shared_preparations}"
            ));
        }
        if seam_ids(&legacy_a) != seam_ids(&shared_a) || seam_ids(&legacy_b) != seam_ids(&shared_b)
        {
            return Err("shared scope evaluation must match per-scope classified seams".into());
        }
        if shared_b.file_fact_cache.hits != 0 || shared_b.file_fact_cache.misses != 0 {
            return Err("secondary scope evaluations must omit duplicated file-fact stats".into());
        }
        let _ = std::fs::remove_dir_all(&root);
        Ok(())
    }

    #[test]
    fn optional_prepared_streamed_inventory_skips_second_preparation() -> Result<(), String> {
        let root = make_tempdir("optional-prepared-streamed")?;
        write_file(
            &root.join("Cargo.toml"),
            "[package]\nname = \"prep4692\"\nversion = \"0.1.0\"\nedition = \"2021\"\n",
        )?;
        write_file(
            &root.join("src/lib.rs"),
            "pub fn discount(total: i32) -> i32 {\n    if total >= 100 { total / 10 } else { 0 }\n}\n",
        )?;
        write_file(
            &root.join("tests/it.rs"),
            "use prep4692::discount;\n\n#[test]\nfn integration() {\n    assert_eq!(discount(200), 20);\n}\n",
        )?;
        let config = RiprConfig::default();
        let changed_files = vec![PathBuf::from("src/lib.rs")];
        let changed_owners = vec!["discount".to_string()];
        let prepared = prepare_diff_scoped_classified_workspace(&root, &config, None)?;
        struct NoopConsumer;
        impl ScopedEvidenceConsumer for NoopConsumer {
            fn in_first_stage(&self, _seam: &RepoSeam) -> bool {
                true
            }
            fn observe(&mut self, _ordinal: usize, _entry: ClassifiedSeam) -> Result<(), String> {
                Ok(())
            }
            fn first_stage_sufficient(&self) -> bool {
                false
            }
            fn retained_payloads(&self) -> usize {
                0
            }
        }
        let (inventory, builds) = diff_scoped_preparation_probe::observe(|| {
            let mut consumer = NoopConsumer;
            inventory_diff_scoped_streamed_seams_with_optional_prepared(
                &root,
                &config,
                &changed_files,
                &changed_owners,
                &mut consumer,
                Some(&prepared),
            )
        });
        inventory?;
        if builds != 0 {
            return Err(format!(
                "prepared handoff must not rebuild the workspace index, got {builds} preparations"
            ));
        }
        let _ = std::fs::remove_dir_all(&root);
        Ok(())
    }

    /// #8547 acceptance 1, build-count proof: a check-shaped sequence
    /// (admission core, main reuse, then both human-output routes over a
    /// shared seam index) starts exactly one workspace index build and
    /// one bounded route build. The reuse step parses only the admitted
    /// extra file through the cache — it is not a second workspace build
    /// — and the second route consumer builds nothing. Counts are the
    /// `index_cached_parse` phase starts the latency trace emits.
    #[test]
    fn check_shaped_sequence_builds_one_workspace_and_one_route_index() -> Result<(), String> {
        use crate::analysis::facts::index_build_probe::observe;
        let root = make_tempdir("build-count-8547")?;
        write_file(
            &root.join("Cargo.toml"),
            "[package]\nname = \"count8547\"\nversion = \"0.1.0\"\nedition = \"2021\"\n",
        )?;
        write_file(
            &root.join("src/lib.rs"),
            "pub fn discount(total: i32) -> i32 {\n    if total >= 100 { total / 10 } else { 0 }\n}\n\n#[cfg(test)]\nmod tests {\n    use super::*;\n\n    #[test]\n    fn high_total_gets_discount() {\n        assert_eq!(discount(200), 20);\n    }\n}\n",
        )?;
        write_file(
            &root.join("tests/it.rs"),
            "use count8547::discount;\n\n#[test]\nfn discount_from_integration() {\n    assert_eq!(discount(50), 0);\n}\n",
        )?;
        let loaded = |paths: &[&str]| -> Vec<(PathBuf, Vec<u8>)> {
            paths
                .iter()
                .map(|path| {
                    (
                        PathBuf::from(path),
                        std::fs::read(root.join(path)).unwrap_or_default(),
                    )
                })
                .collect()
        };
        let core_files = loaded(&["src/lib.rs"]);
        let all_files = loaded(&["src/lib.rs", "tests/it.rs"]);

        let (core, workspace_builds) =
            observe(|| rust_index::build_analysis_index_from_loaded_files(&root, &core_files, &[]));
        let core = core?;
        if workspace_builds != 1 {
            return Err(format!(
                "admission core must be one workspace index build, got {workspace_builds}"
            ));
        }
        let core_lookups = core.file_fact_cache.hits + core.file_fact_cache.misses;
        let (reused, reuse_builds) = observe(|| {
            rust_index::reuse_cached_index_with_loaded_files(core, &root, &all_files, &[])
        });
        let reused = reused?;
        // One incremental parse phase over only the admitted extra: the
        // cache-lookup total grows by that one file, never by the whole
        // file list a second time.
        let reuse_lookups = reused.file_fact_cache.hits + reused.file_fact_cache.misses;
        if reuse_builds != 1 || reuse_lookups != core_lookups + 1 {
            return Err(format!(
                "main reuse must parse only the admitted extra (builds={reuse_builds}, lookups {core_lookups} -> {reuse_lookups})"
            ));
        }
        let (again, unchanged_builds) = observe(|| {
            rust_index::reuse_cached_index_with_loaded_files(reused, &root, &all_files, &[])
        });
        again?;
        if unchanged_builds != 0 {
            return Err(format!(
                "unchanged reuse must build nothing, got {unchanged_builds}"
            ));
        }
        let config = RiprConfig::default();
        let lib = PathBuf::from("src/lib.rs");
        let evidence = vec![PathBuf::from("tests/it.rs")];
        let mut shared: Option<FileSeamIndex> = None;
        let (routes, route_builds) = observe(|| {
            let classified = classify_seams_in_file_with_shared_index(
                &root,
                &config,
                &lib,
                &evidence,
                &mut shared,
                None,
            )?;
            let seams = scoped_file_seams(&root, &config, &lib, &mut shared)?;
            Ok::<_, String>((classified, seams))
        });
        let (_, seams) = routes?;
        if route_builds != 1 {
            return Err(format!(
                "both routes together must build one bounded seam index, got {route_builds}"
            ));
        }
        if seams.is_empty() {
            return Err("build-count fixture must yield at least one route seam".into());
        }
        let _ = std::fs::remove_dir_all(&root);
        Ok(())
    }

    #[test]
    fn streaming_index_build_holds_at_most_one_batch_of_raw_source() -> Result<(), String> {
        let root = make_tempdir("stream-live-bytes")?;
        let loaded = streaming_probe_fixture(&root)?;
        let paths: Vec<PathBuf> = loaded.iter().map(|(path, _)| path.clone()).collect();
        let corpus_bytes: usize = loaded.iter().map(|(_, bytes)| bytes.len()).sum();
        let largest_file = loaded
            .iter()
            .map(|(_, bytes)| bytes.len())
            .max()
            .unwrap_or_default();
        let (streamed, high_water) = crate::analysis::facts::streamed_source_bytes::observe(|| {
            rust_index::build_index_from_paths_with_cache_and_test_harnesses(&root, &paths, &[])
        });
        let streamed = streamed?;
        let _ = std::fs::remove_dir_all(&root);
        if streamed.index.files().len() != paths.len() {
            return Err("streaming build must index every fixture file".into());
        }
        // The instrument saw the reads, and no more than one batch
        // (64 of ~204 similar files) was live at once.
        if high_water < largest_file {
            return Err(format!(
                "live-byte probe saw {high_water} bytes, less than one {largest_file}-byte file"
            ));
        }
        if high_water * 2 > corpus_bytes {
            return Err(format!(
                "streaming build held {high_water} of {corpus_bytes} corpus bytes at once"
            ));
        }
        Ok(())
    }

    /// Drive one inventory entry point that builds from collected state.
    fn run_inventory_path(path: &str, root: &Path, config: &RiprConfig) -> Result<(), String> {
        match path {
            "full" => inventory_classified_seams_report_at_with_config(root, config).map(drop),
            "compact" => inventory_compact_classified_seams_at_with_config(root, config).map(drop),
            "counts" => inventory_seam_grip_class_counts_at_with_config(root, config).map(drop),
            "review" => inventory_diff_scoped_classified_seams_at_with_config(
                root,
                config,
                &[PathBuf::from("src/lib.rs")],
                &["check".into()],
            )
            .map(drop),
            "rerun" => inventory_changed_test_classified_seams_at_with_config_node(
                root,
                config,
                Path::new("tests/basic.rs"),
                None,
            )
            .map(drop)
            .map_err(String::from),
            other => Err(format!("unknown inventory path {other}")),
        }
    }

    /// Whether that entry point's own cache holds an entry under `key`.
    fn stored_inventory_entry(path: &str, root: &Path, key: &RepoSeamCacheKey) -> bool {
        match path {
            "full" => matches!(
                RepoSeamFactCache::at(root).load_classified_seams_with_fallback(key),
                CacheLoad::Hit(_)
            ),
            "compact" => matches!(
                RepoSeamFactCache::at_compact_classified(root)
                    .load_classified_seams_with_fallback(key),
                CacheLoad::Hit(_)
            ),
            "counts" => matches!(
                RepoSeamCountCache::at(root).load_counts(key),
                CacheLoad::Hit(_)
            ),
            _ => false,
        }
    }

    /// Paths that still read the corpus twice (the counts path always, and
    /// the full and compact paths when no fingerprint-derived key proves a
    /// miss, so they keep the hash collect -> cache load -> build order)
    /// refuse a source edited between the hashing read and the index build,
    /// and store nothing from the refused run (#4996). Run unprimed, each
    /// entry point takes that two-read order on every platform.
    #[test]
    fn a_source_edited_between_hash_and_index_reads_is_refused_and_never_cached()
    -> Result<(), String> {
        let _seam_limit_mutators = hold_seam_limit_mutators();
        const ORIGINAL: &str = "pub fn check(value: i32) -> bool { value > 0 }\n";
        const EDITED: &str = "pub fn check(value: i32) -> bool { value >= 10 }\n";
        let config = RiprConfig::default();
        for path in ["full", "compact", "counts"] {
            let root = make_tempdir(&format!("stream-moved-{path}"))?;
            let lib = root.join("src/lib.rs");
            write_file(
                &root.join("Cargo.toml"),
                "[package]\nname = \"demo\"\nversion = \"0.1.0\"\nedition = \"2024\"\n",
            )?;
            write_file(&lib, ORIGINAL)?;
            write_file(
                &root.join("tests/basic.rs"),
                "#[test]\nfn basic() {\n    assert!(demo::check(1));\n}\n",
            )?;
            let original_key = collect_workspace_state(&root, &config)?.cache_key();

            let edit = lib.clone();
            between_passes::install(&root, move || {
                let _ = std::fs::write(&edit, EDITED);
            });
            let refused = run_inventory_path(path, &root, &config);
            if std::fs::read_to_string(&lib).map_err(|err| err.to_string())? != EDITED {
                return Err(format!("{path}: the between-passes edit must have run"));
            }
            let edited_key = collect_workspace_state(&root, &config)?.cache_key();
            if edited_key == original_key {
                return Err(format!("{path}: the edit must change the workspace key"));
            }
            match refused {
                Err(message) if message.contains("changed during analysis") => {}
                other => {
                    return Err(format!(
                        "{path}: a moved source must be refused, got {other:?}"
                    ));
                }
            }
            for key in [&original_key, &edited_key] {
                if stored_inventory_entry(path, &root, key) {
                    return Err(format!("{path}: a refused build must store no entry"));
                }
            }

            // Control: the same workspace, unmoved, completes and stores.
            run_inventory_path(path, &root, &config)?;
            if !stored_inventory_entry(path, &root, &edited_key) {
                return Err(format!("{path}: an unmoved build must store its entry"));
            }
            let _ = std::fs::remove_dir_all(&root);
        }
        Ok(())
    }

    /// The `file_fact_cache` completion carries the measured index build, on
    /// the legacy two-pass order and on the gated single-pass order, for the
    /// full and compact inventories. A constant-zero duration (the index
    /// built by the caller, outside the phase) would make the pilot
    /// `inventory.parse_index` read 0 ms whatever the build cost.
    #[test]
    fn file_fact_cache_phase_reports_the_measured_index_build() -> Result<(), String> {
        let _seam_limit_mutators = hold_seam_limit_mutators();
        let config = RiprConfig::default();
        let mut orders = vec![("full", false), ("compact", false)];
        if cfg!(unix) {
            orders.extend([("full", true), ("compact", true)]);
        }
        for (path, gated) in orders {
            let root = make_tempdir(&format!("phase-build-{path}-{gated}"))?;
            write_file(
                &root.join("Cargo.toml"),
                "[package]\nname = \"demo\"\nversion = \"0.1.0\"\nedition = \"2024\"\n",
            )?;
            write_file(
                &root.join("src/lib.rs"),
                "pub fn check(value: i32) -> bool { value > 0 }\n",
            )?;
            write_file(
                &root.join("tests/basic.rs"),
                "#[test]\nfn basic() {\n    assert!(demo::check(1));\n}\n",
            )?;
            if gated {
                // Priming the fingerprint mapping proves the key misses, so
                // the run builds single-pass before the cache load.
                workspace_cache_key_at_with_config(&root, &config)?;
            }
            let (result, phases) = crate::analysis::resource_cost::record_latency_phases(|| {
                run_inventory_path(path, &root, &config)
            });
            result?;
            let completions: Vec<_> = phases
                .iter()
                .filter(|phase| {
                    phase.phase == "file_fact_cache" && !phase.status.starts_with("start_")
                })
                .collect();
            if completions.len() != 1 {
                return Err(format!(
                    "{path} gated={gated}: expected one file_fact_cache completion, got {phases:?}"
                ));
            }
            if completions[0].duration.is_zero() {
                return Err(format!(
                    "{path} gated={gated}: file_fact_cache completion must carry the measured \
                     index build, got a zero duration"
                ));
            }
            let _ = std::fs::remove_dir_all(&root);
        }
        Ok(())
    }

    /// #8643: on the gated single-pass path there is no hash/index gap
    /// left in which a moved source could be refused: each such run
    /// stores under the hash of exactly the bytes it parsed, and an
    /// edit changes that key, so a later run recomputes instead of
    /// serving the earlier state. On the legacy (non-gated) path the
    /// hashed and parsed bytes are the same for an unmoved corpus, so
    /// the same stored-key expectation holds on both paths. (The
    /// moved-source refusal itself remains pinned on the still-two-pass
    /// diff-scoped reuse paths by
    /// `bound_seams_persisted_hit_refuses_a_source_moved_after_hashing`.)
    #[test]
    fn single_pass_inventory_paths_store_under_the_parsed_bytes_key() -> Result<(), String> {
        let _seam_limit_mutators = hold_seam_limit_mutators();
        const ORIGINAL: &str = "pub fn check(value: i32) -> bool { value > 0 }\n";
        const EDITED: &str = "pub fn check(value: i32) -> bool { value >= 10 }\n";
        let config = RiprConfig::default();
        for path in ["full", "compact", "counts"] {
            let root = make_tempdir(&format!("single-pass-store-{path}"))?;
            let lib = root.join("src/lib.rs");
            write_file(
                &root.join("Cargo.toml"),
                "[package]\nname = \"demo\"\nversion = \"0.1.0\"\nedition = \"2024\"\n",
            )?;
            write_file(&lib, ORIGINAL)?;
            write_file(
                &root.join("tests/basic.rs"),
                "#[test]\nfn basic() {\n    assert!(demo::check(1));\n}\n",
            )?;

            run_inventory_path(path, &root, &config)?;
            let original_key = collect_workspace_state(&root, &config)?.cache_key();
            if !stored_inventory_entry(path, &root, &original_key) {
                return Err(format!(
                    "{path}: an unmoved build must store under its parsed-bytes key"
                ));
            }

            write_file(&lib, EDITED)?;
            run_inventory_path(path, &root, &config)?;
            let edited_key = collect_workspace_state(&root, &config)?.cache_key();
            if edited_key == original_key {
                return Err(format!("{path}: the edit must change the workspace key"));
            }
            if !stored_inventory_entry(path, &root, &edited_key) {
                return Err(format!(
                    "{path}: the edited build must store under the new key"
                ));
            }
            let _ = std::fs::remove_dir_all(&root);
        }
        Ok(())
    }

    /// Issue #6758, #8643: entry points that attempt no cache load
    /// before the build — changed-test and diff-scoped review — derive
    /// the workspace key from the same streaming index read and must
    /// not run the separate hashing pass in
    /// [`collect_workspace_state_from_files`]. The same zero-read
    /// proof holds on the gated fingerprint-miss path of the full and
    /// compact paths: priming only the fingerprint mapping (no
    /// classified entry) proves the key misses, so the run must build
    /// single-pass with zero hash-pass reads. That gate is reachable
    /// only where `corpus_fingerprint` signs (Unix); elsewhere the
    /// legacy hash-then-load order applies and the counts path, which
    /// has no fingerprint key at all, always pays the hashing read.
    #[test]
    fn single_pass_inventory_entry_points_skip_hash_pass_reads() -> Result<(), String> {
        let config = RiprConfig::default();
        for path in ["review", "rerun"] {
            let root = make_tempdir(&format!("hash-pass-skip-{path}"))?;
            write_file(
                &root.join("Cargo.toml"),
                "[package]\nname = \"demo\"\nversion = \"0.1.0\"\nedition = \"2024\"\n",
            )?;
            write_file(
                &root.join("src/lib.rs"),
                "pub fn check(value: i32) -> bool { value > 0 }\n",
            )?;
            write_file(
                &root.join("tests/basic.rs"),
                "#[test]\nfn basic() {\n    assert!(demo::check(1));\n}\n",
            )?;
            let (result, hash_reads) =
                super::hash_pass_source_reads::observe(|| run_inventory_path(path, &root, &config));
            result?;
            if hash_reads != 0 {
                return Err(format!(
                    "{path}: hashing pass must not read sources, got {hash_reads} reads"
                ));
            }
            let _ = std::fs::remove_dir_all(&root);
        }
        #[cfg(unix)]
        for path in ["full", "compact"] {
            let root = make_tempdir(&format!("hash-pass-skip-gated-{path}"))?;
            write_file(
                &root.join("Cargo.toml"),
                "[package]\nname = \"demo\"\nversion = \"0.1.0\"\nedition = \"2024\"\n",
            )?;
            write_file(
                &root.join("src/lib.rs"),
                "pub fn check(value: i32) -> bool { value > 0 }\n",
            )?;
            write_file(
                &root.join("tests/basic.rs"),
                "#[test]\nfn basic() {\n    assert!(demo::check(1));\n}\n",
            )?;
            // Prime fingerprint -> hash mapping without storing any
            // classified entry, so the fingerprint load misses and the
            // gated single-pass build is the only correct next step.
            workspace_cache_key_at_with_config(&root, &config)?;
            let (result, hash_reads) =
                super::hash_pass_source_reads::observe(|| run_inventory_path(path, &root, &config));
            result?;
            if hash_reads != 0 {
                return Err(format!(
                    "{path}: gated single-pass build must not read sources in the hashing pass, got {hash_reads} reads"
                ));
            }
            let _ = std::fs::remove_dir_all(&root);
        }
        // Counts has no fingerprint-derived key, so it intentionally
        // keeps the legacy hashing read before its cache load.
        let root = make_tempdir("hash-pass-counts-legacy")?;
        write_file(
            &root.join("Cargo.toml"),
            "[package]\nname = \"demo\"\nversion = \"0.1.0\"\nedition = \"2024\"\n",
        )?;
        write_file(
            &root.join("src/lib.rs"),
            "pub fn check(value: i32) -> bool { value > 0 }\n",
        )?;
        write_file(
            &root.join("tests/basic.rs"),
            "#[test]\nfn basic() {\n    assert!(demo::check(1));\n}\n",
        )?;
        let (result, hash_reads) =
            super::hash_pass_source_reads::observe(|| run_inventory_path("counts", &root, &config));
        result?;
        if hash_reads == 0 {
            return Err(
                "counts: legacy path must run the hashing pass before its cache load".into(),
            );
        }
        let _ = std::fs::remove_dir_all(&root);
        Ok(())
    }

    #[test]
    fn streaming_collect_fails_closed_on_unreadable_file() -> Result<(), String> {
        let root = make_tempdir("stream-collect-missing")?;
        let config = RiprConfig::default();
        match collect_workspace_state_from_files(
            &root,
            &config,
            vec![PathBuf::from("src/missing.rs")],
        ) {
            Ok(_) => Err("collect must fail closed for an unreadable file".into()),
            Err(err) => {
                if err.contains("read ") && err.contains("missing.rs") {
                    let _ = std::fs::remove_dir_all(&root);
                    Ok(())
                } else {
                    Err(format!("unexpected collect error shape: {err}"))
                }
            }
        }
    }

    #[test]
    fn cache_store_status_label_is_trace_safe() {
        let skip_reason = format!(
            "skipped_large_entry_seams_38124_limit_{}",
            CLASSIFIED_SEAM_CACHE_STORE_LIMIT
        );
        let expected_skip_label = format!(
            "ignored_skipped_large_entry_seams_38124_limit_{}",
            CLASSIFIED_SEAM_CACHE_STORE_LIMIT
        );
        assert_eq!(cache_store_status_label(&skip_reason), expected_skip_label);
        assert_eq!(
            cache_store_status_label("write cache failed: access denied"),
            "ignored_write_cache_failed__access_denied"
        );
    }

    #[test]
    fn repo_exposure_seam_limit_parser_accepts_positive_integer_or_zero_opt_out() {
        let env = REPO_EXPOSURE_SEAM_LIMIT_ENV;
        assert_eq!(parse_seam_limit(env, "8000"), Ok(Some(8000)));
        assert_eq!(parse_seam_limit(env, " 12 "), Ok(Some(12)));
        assert_eq!(parse_seam_limit(env, "0"), Ok(None));
    }

    #[test]
    fn seam_limit_parser_refuses_values_that_are_not_a_count() -> Result<(), String> {
        // #4529: before, every unparseable value fell into the `0` opt-out
        // and silently removed the memory guard. `+0` and `00` parse as zero
        // too, but only the exact spelling `0` is the opt-out (#4606 review).
        for value in ["-1", "not-a-number", "1k", "", "1.5", "+0", "00"] {
            let Err(error) = parse_seam_limit(REPO_EXPOSURE_SEAM_LIMIT_ENV, value) else {
                return Err(format!(
                    "`{value}` must be refused, not read as a cap or the opt-out"
                ));
            };
            if !(error.starts_with("RIPR_REPO_EXPOSURE_SEAM_LIMIT `")
                && error.contains("or 0 to remove the cap"))
            {
                return Err(format!(
                    "error must name the variable and the repair: {error}"
                ));
            }
        }
        Ok(())
    }

    #[test]
    fn seam_limit_env_reader_keeps_default_and_refuses_non_unicode() -> Result<(), String> {
        assert_eq!(
            seam_limit_from_env(
                PILOT_SEAM_BUDGET_ENV,
                DEFAULT_PILOT_SEAM_BUDGET,
                Err(std::env::VarError::NotPresent),
            ),
            Ok(Some((DEFAULT_PILOT_SEAM_BUDGET, SeamLimitSource::Default)))
        );
        assert_eq!(
            seam_limit_from_env(
                PILOT_SEAM_BUDGET_ENV,
                DEFAULT_PILOT_SEAM_BUDGET,
                Ok("7".into())
            ),
            Ok(Some((7, SeamLimitSource::Configured)))
        );
        assert!(
            seam_limit_from_env(
                PILOT_SEAM_BUDGET_ENV,
                DEFAULT_PILOT_SEAM_BUDGET,
                Ok("abc".into()),
            )
            .is_err_and(|error| error.starts_with("RIPR_PILOT_SEAM_BUDGET `abc`"))
        );
        assert!(matches!(
            seam_limit_from_env(
                PILOT_SEAM_BUDGET_ENV,
                DEFAULT_PILOT_SEAM_BUDGET,
                Err(std::env::VarError::NotUnicode(std::ffi::OsString::new())),
            ),
            Err(error) if error.starts_with("RIPR_PILOT_SEAM_BUDGET is not valid UTF-8 (got ")
        ));
        // The escaped invalid value rides in the error, like the Unicode
        // branch's `{value}`; a value the user cannot see cannot be corrected.
        #[cfg(windows)]
        let non_unicode = {
            use std::os::windows::ffi::OsStringExt;
            std::ffi::OsString::from_wide(&[0xD800, 0x0061])
        };
        #[cfg(unix)]
        let non_unicode = {
            use std::os::unix::ffi::OsStringExt;
            std::ffi::OsString::from_vec(vec![0xFF, 0x61])
        };
        let Err(error) = seam_limit_from_env(
            PILOT_SEAM_BUDGET_ENV,
            DEFAULT_PILOT_SEAM_BUDGET,
            Err(std::env::VarError::NotUnicode(non_unicode)),
        ) else {
            return Err("a non-UTF-8 value must be refused".to_string());
        };
        assert!(
            error.starts_with("RIPR_PILOT_SEAM_BUDGET is not valid UTF-8 (got ")
                && error.ends_with("): set a positive seam count, or 0 to remove the cap"),
            "the error names the variable and the accepted forms: {error}"
        );
        assert!(
            error.contains(r"\u{") || error.contains("\\x"),
            "the escaped invalid value must ride in the error: {error}"
        );
        Ok(())
    }

    #[test]
    fn classified_inventory_returns_collect_error_for_non_directory_root() -> Result<(), String> {
        let root = make_tempdir("collect-error")?;
        let file_root = root.join("not-a-directory");
        write_file(&file_root, "not a directory")?;

        let result = inventory_classified_seams_at(&file_root);
        if result.is_ok() {
            return Err("inventory should fail when root is not a directory".to_string());
        }

        let _ = std::fs::remove_dir_all(&root);
        Ok(())
    }

    #[test]
    fn uncached_inventory_surfaces_discover_error_for_non_directory_root() -> Result<(), String> {
        let root = make_tempdir("uncached-discover-error")?;
        let file_root = root.join("not-a-directory");
        write_file(&file_root, "not a directory")?;

        let result =
            inventory_classified_seams_uncached_with_config(&file_root, &RiprConfig::default());
        assert!(
            result.is_err(),
            "uncached inventory should surface discover_rust_files error for non-directory root"
        );

        let _ = std::fs::remove_dir_all(&root);
        Ok(())
    }

    #[test]
    fn seam_walker_skips_paths_not_present_in_the_index() {
        // The repo walker keeps its production-file list and the index
        // in lockstep, but in tests the two can diverge when a caller
        // passes a synthetic file list. The early-continue at the
        // `index.files().get(path)` lookup is what keeps the walker
        // crash-free in that case.
        let index = RustIndex::default();
        let seams = inventory_seams_from_index(&[PathBuf::from("missing.rs")], &index);
        assert!(
            seams.is_empty(),
            "expected no seams for paths absent from the index, got {}",
            seams.len()
        );
    }

    #[test]
    fn seam_walker_skips_unsafe_boundary_shapes() {
        // `seam_kind_from_probe_shape` maps every known kind explicitly;
        // unsafe boundaries are dropped rather than given a fallback seam
        // kind. Unrecognized wire strings cannot reach the walker: they
        // fail at the decode boundary (see
        // probe_shape_kind_rejects_unknown_wire_strings_at_decode).
        let path = PathBuf::from("src/lib.rs");
        let owner = FunctionFact {
            id: SymbolId(format!("{}::owner", path.display())),
            name: "owner".to_string(),
            file: path.clone(),
            start_line: 1,
            end_line: 5,
            body: String::new().into(),
            calls: crate::analysis::facts::SharedFactSlice::empty(),
            returns: Vec::new(),
            literals: crate::analysis::facts::SharedFactSlice::empty(),
            source_role: FunctionSourceRole::Production,
            attrs: crate::analysis::facts::SharedFactSlice::empty(),
            impl_attrs: Vec::new(),
            nested_fn_names: crate::analysis::facts::SharedFactSlice::empty(),
            let_bindings: crate::analysis::facts::SharedFactSlice::empty(),
            item: Default::default(),
            impl_context: Default::default(),
        };
        let mut index = RustIndex::default();
        index.push_function(owner.clone());
        index.insert_file_only(
            path.clone(),
            FileFacts {
                path: path.clone(),
                functions: vec![owner],
                probe_shapes: vec![ProbeShapeFact {
                    start_line: 2,
                    end_line: 2,
                    start_byte: 16,
                    end_byte: 26,
                    kind: ProbeShapeKind::UnsafeBoundary,
                    text: "owner_body".into(),
                    value_consumed: false,
                    source_lines: None,
                }],
                ..FileFacts::default()
            },
        );

        let seams = inventory_seams_from_index(&[path], &index);
        let kinds = seams.iter().map(|s| s.kind().as_str()).collect::<Vec<_>>();
        assert!(
            seams.is_empty(),
            "expected no seams for unsafe-boundary shapes, got kinds {kinds:?}"
        );
    }

    #[test]
    fn seam_walker_skips_shapes_whose_owner_function_is_marked_test() {
        // Inline `#[test]` modules inside production files share the
        // file with real production code. The walker drops shapes whose
        // owner is itself a test function so the seam inventory stays
        // production-only even when the layout role alone cannot
        // exclude the file outright.
        let path = PathBuf::from("src/lib.rs");
        let test_owner = FunctionFact {
            id: SymbolId(format!("{}::tests::predicate_inside_test", path.display())),
            name: "predicate_inside_test".to_string(),
            file: path.clone(),
            start_line: 10,
            end_line: 14,
            body: String::new().into(),
            calls: crate::analysis::facts::SharedFactSlice::empty(),
            returns: Vec::new(),
            literals: crate::analysis::facts::SharedFactSlice::empty(),
            source_role: FunctionSourceRole::TestAttribute,
            attrs: vec!["#[test]".to_string()].into(),
            impl_attrs: Vec::new(),
            nested_fn_names: crate::analysis::facts::SharedFactSlice::empty(),
            let_bindings: crate::analysis::facts::SharedFactSlice::empty(),
            item: Default::default(),
            impl_context: Default::default(),
        };
        let mut index = RustIndex::default();
        index.push_function(test_owner.clone());
        index.insert_file_only(
            path.clone(),
            FileFacts {
                path: path.clone(),
                functions: vec![test_owner],
                probe_shapes: vec![ProbeShapeFact {
                    start_line: 11,
                    end_line: 11,
                    start_byte: 120,
                    end_byte: 126,
                    kind: ProbeShapeKind::Predicate,
                    text: "x >= 0".into(),
                    value_consumed: false,
                    source_lines: None,
                }],
                ..FileFacts::default()
            },
        );

        let seams = inventory_seams_from_index(&[path], &index);
        let owners = seams
            .iter()
            .map(|s| s.owner().to_string())
            .collect::<Vec<_>>();
        assert!(
            seams.is_empty(),
            "expected no seams when the only owner carries an evidence role, got owners {owners:?}"
        );
    }

    #[test]
    fn compact_seam_class_counts_match_full_classification_for_small_workspace()
    -> Result<(), String> {
        let root = make_tempdir("compact-counts")?;
        write_file(
            &root.join("src/foo.rs"),
            "pub fn discount(amount: i32, threshold: i32) -> bool { amount >= threshold }\n",
        )?;
        write_file(
            &root.join("tests/foo_test.rs"),
            "#[test] fn discount_calls_owner() { assert!(x::discount(100, 100)); }\n",
        )?;

        let full = inventory_classified_seams_uncached_with_config(&root, &RiprConfig::default())?;
        let compact =
            inventory_seam_grip_class_counts_uncached_with_config(&root, &RiprConfig::default())?;
        if compact.analyzed_seams() != full.len() {
            return Err(format!(
                "compact analyzed count {} did not match full classified count {}",
                compact.analyzed_seams(),
                full.len()
            ));
        }
        for class in super::super::seams::SeamGripClass::ALL {
            let full_count = full.iter().filter(|entry| entry.class == class).count();
            let compact_count = compact.count_for(class);
            if compact_count != full_count {
                return Err(format!(
                    "compact count for {} was {}, full count was {}",
                    class.as_str(),
                    compact_count,
                    full_count
                ));
            }
        }

        let _ = std::fs::remove_dir_all(&root);
        Ok(())
    }

    #[test]
    fn given_cached_seam_class_counts_when_badge_count_runs_then_cached_counts_are_returned()
    -> Result<(), String> {
        let _seam_limit_mutators = hold_seam_limit_mutators();
        let root = make_tempdir("count-cache")?;
        write_file(
            &root.join("src/foo.rs"),
            "pub fn discount(amount: i32, threshold: i32) -> bool { amount >= threshold }\n",
        )?;

        let cold = inventory_seam_grip_class_counts_at_with_config(&root, &RiprConfig::default())?;
        if cold.analyzed_seams() == 0 {
            return Err("cold count path should analyze at least one seam".into());
        }

        let entries = list_count_cache_entries(&root)?;
        if entries.len() != 1 {
            return Err(format!(
                "expected exactly 1 count cache entry, got {}",
                entries.len()
            ));
        }
        let cache_file = &entries[0];
        let bytes = std::fs::read(cache_file)
            .map_err(|err| format!("read {}: {err}", cache_file.display()))?;
        let mut envelope: serde_json::Value =
            serde_json::from_slice(&bytes).map_err(|err| format!("parse count cache: {err}"))?;
        envelope["counts"]["analyzed_seams"] = serde_json::json!(0);
        envelope["counts"]["counts"] = serde_json::json!({});
        let rewritten =
            serde_json::to_vec(&envelope).map_err(|err| format!("encode count cache: {err}"))?;
        std::fs::write(cache_file, rewritten)
            .map_err(|err| format!("rewrite {}: {err}", cache_file.display()))?;

        let warm = inventory_seam_grip_class_counts_at_with_config(&root, &RiprConfig::default())?;
        if warm.analyzed_seams() != 0 {
            return Err(format!(
                "warm count path should return cached analyzed_seams=0, got {}",
                warm.analyzed_seams()
            ));
        }

        let _ = std::fs::remove_dir_all(&root);
        Ok(())
    }

    #[test]
    fn given_corrupt_count_cache_entry_when_badge_count_runs_then_uncached_path_computes_without_failure()
    -> Result<(), String> {
        let _seam_limit_mutators = hold_seam_limit_mutators();
        let root = make_tempdir("count-cache-corrupt")?;
        write_file(
            &root.join("src/foo.rs"),
            "pub fn discount(amount: i32, threshold: i32) -> bool { amount >= threshold }\n",
        )?;

        let state = collect_workspace_state(&root, &RiprConfig::default())?;
        let key = state.cache_key();
        let dir = count_cache_dir_under(&root);
        std::fs::create_dir_all(&dir).map_err(|err| format!("mkdir {}: {err}", dir.display()))?;
        let entry = dir.join(key.filename());
        std::fs::write(&entry, b"{not valid json")
            .map_err(|err| format!("write corrupt count entry: {err}"))?;

        let result =
            inventory_seam_grip_class_counts_at_with_config(&root, &RiprConfig::default())?;
        if result.analyzed_seams() == 0 {
            return Err("count path should compute real seams when count cache is corrupt".into());
        }

        let _ = std::fs::remove_dir_all(&root);
        Ok(())
    }

    #[test]
    fn given_count_cache_store_fails_when_badge_count_runs_then_analysis_result_is_still_returned()
    -> Result<(), String> {
        let _seam_limit_mutators = hold_seam_limit_mutators();
        let root = make_tempdir("count-cache-storefail")?;
        write_file(
            &root.join("src/foo.rs"),
            "pub fn discount(amount: i32, threshold: i32) -> bool { amount >= threshold }\n",
        )?;

        let state = collect_workspace_state(&root, &RiprConfig::default())?;
        let key = state.cache_key();
        let dir = count_cache_dir_under(&root);
        std::fs::create_dir_all(dir.join(key.filename()))
            .map_err(|err| format!("mkdir count conflict path: {err}"))?;

        let result =
            inventory_seam_grip_class_counts_at_with_config(&root, &RiprConfig::default())?;
        if result.analyzed_seams() == 0 {
            return Err(
                "count path should return real seams even when count cache write fails".into(),
            );
        }

        let _ = std::fs::remove_dir_all(&root);
        Ok(())
    }

    #[test]
    fn given_cached_compact_classified_seams_when_badge_projection_runs_then_cached_seams_are_returned()
    -> Result<(), String> {
        let _seam_limit_mutators = hold_seam_limit_mutators();
        let root = make_tempdir("compact-classified-cache")?;
        write_file(
            &root.join("src/foo.rs"),
            "pub fn discount(amount: i32, threshold: i32) -> bool { amount >= threshold }\n",
        )?;

        let cold =
            inventory_compact_classified_seams_at_with_config(&root, &RiprConfig::default())?;
        if cold.is_empty() {
            return Err("cold compact path should classify at least one seam".into());
        }

        let entries = list_compact_cache_entries(&root)?;
        if entries.len() != 1 {
            return Err(format!(
                "expected exactly 1 compact classified cache entry, got {}",
                entries.len()
            ));
        }
        // Seed a valid alternate payload through the actual writer. Integrity is not authenticity:
        // an authorized writer can recompute a checksum; this remains an observable cache-hit control.
        let state = collect_workspace_state(&root, &RiprConfig::default())?;
        let key = state.cache_key();
        let cache = RepoSeamFactCache::at_compact_classified(&root);
        cache.store_classified_seams_with_limit(&key, &[], None, 10)?;

        let warm =
            inventory_compact_classified_seams_at_with_config(&root, &RiprConfig::default())?;
        if !warm.is_empty() {
            return Err(format!(
                "warm compact path should return cached (empty) seams, got {} seams",
                warm.len()
            ));
        }

        let _ = std::fs::remove_dir_all(&root);
        Ok(())
    }

    #[test]
    fn given_corrupt_compact_classified_cache_entry_when_badge_projection_runs_then_uncached_path_computes_without_failure()
    -> Result<(), String> {
        let _seam_limit_mutators = hold_seam_limit_mutators();
        let root = make_tempdir("compact-classified-cache-corrupt")?;
        write_file(
            &root.join("src/foo.rs"),
            "pub fn discount(amount: i32, threshold: i32) -> bool { amount >= threshold }\n",
        )?;

        let state = collect_workspace_state(&root, &RiprConfig::default())?;
        let key = state.cache_key();
        let dir = compact_cache_dir_under(&root);
        std::fs::create_dir_all(&dir).map_err(|err| format!("mkdir {}: {err}", dir.display()))?;
        let entry = dir.join(key.filename());
        std::fs::write(&entry, b"{not valid json")
            .map_err(|err| format!("write corrupt compact entry: {err}"))?;

        let result =
            inventory_compact_classified_seams_at_with_config(&root, &RiprConfig::default())?;
        if result.is_empty() {
            return Err("compact path should compute real seams when cache is corrupt".into());
        }

        let _ = std::fs::remove_dir_all(&root);
        Ok(())
    }

    #[test]
    fn given_compact_classified_cache_store_fails_when_badge_projection_runs_then_analysis_result_is_still_returned()
    -> Result<(), String> {
        let _seam_limit_mutators = hold_seam_limit_mutators();
        let root = make_tempdir("compact-classified-cache-storefail")?;
        write_file(
            &root.join("src/foo.rs"),
            "pub fn discount(amount: i32, threshold: i32) -> bool { amount >= threshold }\n",
        )?;

        let state = collect_workspace_state(&root, &RiprConfig::default())?;
        let key = state.cache_key();
        let dir = compact_cache_dir_under(&root);
        std::fs::create_dir_all(dir.join(key.filename()))
            .map_err(|err| format!("mkdir compact conflict path: {err}"))?;

        let result =
            inventory_compact_classified_seams_at_with_config(&root, &RiprConfig::default())?;
        if result.is_empty() {
            return Err("compact path should return real seams even when cache write fails".into());
        }

        let _ = std::fs::remove_dir_all(&root);
        Ok(())
    }

    #[test]
    fn integrity_invalid_classified_payload_recomputes_full_and_compact_consumers()
    -> Result<(), String> {
        let _seam_limit_mutators = hold_seam_limit_mutators();
        for compact in [false, true] {
            let root = make_tempdir("integrity-consumer")?;
            write_file(
                &root.join("src/foo.rs"),
                "pub fn discount(amount: i32) -> bool { amount >= 5 }\n",
            )?;
            let read = || {
                if compact {
                    inventory_compact_classified_seams_at_with_config(&root, &RiprConfig::default())
                } else {
                    inventory_classified_seams_at(&root)
                }
            };
            let cold = read()?;
            if cold.is_empty() {
                return Err("consumer fixture must contain classified seams".to_owned());
            }
            let entries = if compact {
                list_compact_cache_entries(&root)?
            } else {
                list_cache_entries(&root)?
            };
            if entries.len() != 1 {
                return Err("expected one actual writer entry".to_owned());
            }
            let path = entries.first().ok_or("missing seeded entry")?;
            let original = std::fs::read(path).map_err(|err| err.to_string())?;
            let mut edited: serde_json::Value =
                serde_json::from_slice(&original).map_err(|err| err.to_string())?;
            let seams = edited
                .get_mut("classified_seams")
                .and_then(|body| body.get_mut("seams"))
                .and_then(|value| value.as_array_mut())
                .ok_or("missing seams")?;
            let summary = seams
                .first_mut()
                .and_then(|seam| seam.get_mut("evidence"))
                .and_then(|evidence| evidence.get_mut("reach"))
                .and_then(|reach| reach.get_mut("summary"))
                .ok_or("missing observed summary")?;
            *summary = serde_json::Value::String("fabricated evidence".to_owned());
            std::fs::write(
                path,
                serde_json::to_vec(&edited).map_err(|err| err.to_string())?,
            )
            .map_err(|err| err.to_string())?;
            let recovered = read()?;
            let expected = serde_json::to_vec(&cold).map_err(|err| err.to_string())?;
            if serde_json::to_vec(&recovered).map_err(|err| err.to_string())? != expected {
                return Err("integrity recovery must preserve every cold evidence field".to_owned());
            }
            let warm = read()?;
            if serde_json::to_vec(&warm).map_err(|err| err.to_string())? != expected {
                return Err("corrected entry must warm-hit original evidence".to_owned());
            }
            let _ = std::fs::remove_dir_all(&root);
        }
        Ok(())
    }

    /// #13340: an entry written by pre-fix code from a failed walk (stand-in
    /// evidence under the current schema and key) is a miss, never a complete
    /// replay; a valid entry for the same key still hits.
    #[test]
    fn given_prefix_stand_in_entry_when_inventory_loads_then_it_is_a_miss() -> Result<(), String> {
        let root = make_tempdir("prefix-stand-in-entry")?;
        write_file(
            &root.join("src/foo.rs"),
            "pub fn discount(amount: i32, threshold: i32) -> bool { amount >= threshold }\n",
        )?;
        let key = workspace_cache_key_at_with_config(&root, &RiprConfig::default())?;
        let cache = RepoSeamFactCache::at(&root);
        let failed = {
            let _armed = test_grip_evidence::WarmPanicGuard::arm(1);
            inventory_classified_seams_at(&root)?
        };
        if failed.is_empty()
            || !failed
                .iter()
                .all(|entry| test_grip_evidence::is_incomplete_stand_in(&entry.evidence))
        {
            return Err("armed warm must yield stand-in seams".into());
        }
        // Write the entry the way pre-fix code did: through the real store.
        cache.store_classified_seams_with_limit_and_fallback(&key, &failed, None, &[], 20_000)?;
        let loaded = cache.load_classified_seams_with_fallback(&key);
        if !matches!(loaded, CacheLoad::Hit(_)) {
            return Err("fixture must persist the stand-in entry".into());
        }
        if !matches!(reject_stand_in_entry(loaded), CacheLoad::Miss) {
            return Err("a stand-in entry must be treated as a miss".into());
        }
        let rerun = inventory_classified_seams_at(&root)?;
        if rerun.is_empty()
            || rerun
                .iter()
                .any(|entry| test_grip_evidence::is_incomplete_stand_in(&entry.evidence))
        {
            return Err("the rerun must recompute real evidence, not replay the stand-in".into());
        }
        // Control: the recomputed (valid) entry now replaces it and hits.
        let control = reject_stand_in_entry(cache.load_classified_seams_with_fallback(&key));
        let _ = std::fs::remove_dir_all(&root);
        match control {
            CacheLoad::Hit((seams, ..)) if seams.len() == rerun.len() => Ok(()),
            _ => Err("a valid entry must still hit".into()),
        }
    }

    /// #13340: a full classified walk whose evidence warm panicked (#11524)
    /// is returned fail-closed but never written to the classified-seam
    /// cache, so the next run recomputes instead of replaying the stand-in.
    #[test]
    fn given_failed_evidence_warm_when_inventory_runs_then_nothing_is_cached() -> Result<(), String>
    {
        let root = make_tempdir("failed-warm-not-cached")?;
        write_file(
            &root.join("src/foo.rs"),
            "pub fn discount(amount: i32, threshold: i32) -> bool { amount >= threshold }\n",
        )?;

        let failed = {
            let _armed = test_grip_evidence::WarmPanicGuard::arm(1);
            inventory_classified_seams_at(&root)?
        };
        if failed.is_empty() {
            return Err("fixture must classify at least one seam".into());
        }
        if !failed.iter().all(|entry| {
            entry.evidence.reach.summary == test_grip_evidence::SEAM_EVIDENCE_INCOMPLETE
        }) {
            return Err("an armed warm must fail every seam closed".into());
        }
        let after_failed = list_cache_entries(&root)?.len();
        if after_failed != 0 {
            return Err(format!(
                "a failed walk must not be cached, found {after_failed} entries"
            ));
        }

        let compact_after_failed = list_compact_cache_entries(&root)?.len();
        if compact_after_failed != 0 {
            return Err(format!(
                "a failed walk must not publish compact entries, found {compact_after_failed}"
            ));
        }

        // Control: unarmed, the same workspace computes real evidence and is
        // cached exactly once.
        let healthy = inventory_classified_seams_at(&root)?;
        let after_healthy = list_cache_entries(&root)?.len();
        let _ = std::fs::remove_dir_all(&root);
        if healthy.iter().any(|entry| {
            entry.evidence.reach.summary == test_grip_evidence::SEAM_EVIDENCE_INCOMPLETE
        }) {
            return Err("an unarmed rerun must not replay the stand-in".into());
        }
        if after_healthy != 1 {
            return Err(format!(
                "a complete walk is cached once, found {after_healthy}"
            ));
        }
        Ok(())
    }

    #[test]
    fn given_cached_classified_seams_when_inventory_runs_then_cached_seams_are_returned()
    -> Result<(), String> {
        // The cold/warm comparison reads the effective seam limit twice; hold
        // the cap mutators so a concurrent pilot or repair test cannot move
        // it between the reads (#12421).
        let _seam_limit_mutators = hold_seam_limit_mutators();
        let root = make_tempdir("warm-hit")?;
        write_file(
            &root.join("src/foo.rs"),
            "pub fn discount(amount: i32, threshold: i32) -> bool { amount >= threshold }\n",
        )?;

        // Cold pass: classifies the predicate seam, writes cache.
        let cold = inventory_classified_seams_at(&root)?;
        if cold.is_empty() {
            return Err("cold path should classify at least one seam from foo.rs".into());
        }

        // Replace the cache file's `classified_seams` with `[]`
        // without changing the key fields. If the warm path returns
        // `[]`, the cache was read; if it returns the cold result,
        // the cache was bypassed.
        let entries = list_cache_entries(&root)?;
        if entries.len() != 1 {
            return Err(format!(
                "expected exactly 1 cache entry, got {}",
                entries.len()
            ));
        }
        // Seed a valid alternate payload through the actual writer. Integrity is not authenticity:
        // an authorized writer can recompute a checksum; this remains an observable cache-hit control.
        let state = collect_workspace_state(&root, &RiprConfig::default())?;
        let key = state.cache_key();
        let cache = RepoSeamFactCache::at(&root);
        cache.store_classified_seams_with_limit(&key, &[], None, 10)?;

        let warm = inventory_classified_seams_at(&root)?;
        if !warm.is_empty() {
            return Err(format!(
                "warm path should return cached (empty) seams, got {} seams",
                warm.len()
            ));
        }

        let _ = std::fs::remove_dir_all(&root);
        Ok(())
    }

    #[cfg(not(unix))]
    #[test]
    fn given_preserved_signature_when_content_is_swapped_then_stale_seams_are_not_served()
    -> Result<(), String> {
        // The cold/warm comparison reads the effective seam limit twice; hold
        // the cap mutators so a concurrent pilot or repair test cannot move
        // it between the reads (#12421).
        let _seam_limit_mutators = hold_seam_limit_mutators();
        // The scenario the issue #2108 fast path got wrong on non-unix
        // platforms, now pinned at its repaired outcome (#3848). Every file
        // keeps its (path, mtime, size) signature across a same-length edit
        // that restores the modification time, so a stat-only signature
        // reproduces exactly and the stored mapping would serve an aggregate
        // hash taken before the edit. There is no field of the non-unix stat
        // tuple that moves on every content write, so `corpus_fingerprint`
        // produces no signature there at all and the warm run must re-read
        // the corpus and classify the content that is actually on disk.
        //
        // The cache entry is doctored to empty first, so serving it is
        // observable: an empty result means the stale entry was served, a
        // non-empty result means the swapped content was read. Until #3848
        // this test asserted the empty result as the intended behavior.
        //
        // On unix the same rewrite invalidates through the inode change time
        // instead — see the unix-gated companion test below.
        let root = make_tempdir("fingerprint-stale-refused")?;
        write_file(
            &root.join("src/foo.rs"),
            "pub fn discount(amount: i32, threshold: i32) -> bool { amount >= threshold }\n",
        )?;

        // Cold pass: classifies the seam, writes the seam cache entry and
        // the corpus fingerprint mapping.
        let cold = inventory_classified_seams_at(&root)?;
        if cold.is_empty() {
            return Err("cold path should classify at least one seam from foo.rs".into());
        }

        // Doctor the cache entry so a hit is observable: if the warm path
        // returns `[]`, it read the cache; if it recomputes, it returns
        // the real (non-empty) classification.
        let entries = list_cache_entries(&root)?;
        if entries.len() != 1 {
            return Err(format!(
                "expected exactly 1 cache entry, got {}",
                entries.len()
            ));
        }
        // Seed a valid alternate payload through the actual writer. Integrity is not authenticity:
        // an authorized writer can recompute a checksum; this remains an observable cache-hit control.
        let state = collect_workspace_state(&root, &RiprConfig::default())?;
        let key = state.cache_key();
        let cache = RepoSeamFactCache::at(&root);
        cache.store_classified_seams_with_limit(&key, &[], None, 10)?;

        // Swap the bytes for same-length different content and restore the
        // original mtime, keeping the (path, mtime, size) signature intact.
        let original_mtime = std::fs::metadata(root.join("src/foo.rs"))
            .and_then(|metadata| metadata.modified())
            .map_err(|err| format!("stat mtime: {err}"))?;
        write_file(
            &root.join("src/foo.rs"),
            "pub fn discount(amount: i32, threshold: i32) -> bool { amount <= threshold }\n",
        )?;
        let file = std::fs::File::options()
            .write(true)
            .open(root.join("src/foo.rs"))
            .map_err(|err| format!("open for set_modified: {err}"))?;
        file.set_modified(original_mtime)
            .map_err(|err| format!("set_modified: {err}"))?;

        let warm = inventory_classified_seams_at(&root)?;
        if warm.is_empty() {
            return Err(
                "a same-length edit that restores the modification time must not be answered \
                 from the mapping written before it: with no content-change witness in the \
                 non-unix stat tuple the warm run must re-read the corpus and return the \
                 swapped content's seams, and it returned the doctored (empty) cache entry \
                 instead"
                    .into(),
            );
        }
        if warm.len() != cold.len() {
            return Err(format!(
                "the re-read run should classify the same seam count as a cold run over the \
                 swapped content, got {} against {} cold",
                warm.len(),
                cold.len()
            ));
        }

        let _ = std::fs::remove_dir_all(&root);
        Ok(())
    }

    /// Unix companion to the test above (codex P2 on #2175): the same
    /// mtime-preserving rewrite bumps the inode change time, so the
    /// fingerprint changes, the doctored cache entry under the old key is
    /// NOT served, and the rerun recomputes from the swapped content. Both
    /// platforms therefore refuse the stale entry; they differ in how, since
    /// unix has a witness to invalidate against and non-unix has none.
    #[cfg(unix)]
    #[test]
    fn given_mtime_preserving_rewrite_when_inventory_reruns_then_ctime_invalidates_mapping()
    -> Result<(), String> {
        // The cold/warm comparison reads the effective seam limit twice; hold
        // the cap mutators so a concurrent pilot or repair test cannot move
        // it between the reads (#12421).
        let _seam_limit_mutators = hold_seam_limit_mutators();
        let root = make_tempdir("fingerprint-ctime-invalidate")?;
        write_file(
            &root.join("src/foo.rs"),
            "pub fn discount(amount: i32, threshold: i32) -> bool { amount >= threshold }\n",
        )?;

        let cold = inventory_classified_seams_at(&root)?;
        if cold.is_empty() {
            return Err("cold path should classify at least one seam from foo.rs".into());
        }
        let cold_key = workspace_cache_key_at_with_config(&root, &RiprConfig::default())?;

        // Doctor the cache entry so serving it would be observable.
        let entries = list_cache_entries(&root)?;
        if entries.len() != 1 {
            return Err(format!(
                "expected exactly 1 cache entry, got {}",
                entries.len()
            ));
        }
        // Seed a valid alternate payload through the actual writer. Integrity is not authenticity:
        // an authorized writer can recompute a checksum; this remains an observable cache-hit control.
        let state = collect_workspace_state(&root, &RiprConfig::default())?;
        let key = state.cache_key();
        let cache = RepoSeamFactCache::at(&root);
        cache.store_classified_seams_with_limit(&key, &[], None, 10)?;

        // Same-size rewrite with the mtime explicitly restored — what
        // `rsync -a` / `cp --preserve=timestamps` do. On unix the ctime
        // still bumps, so the fingerprint must invalidate. The tick wait
        // (identical bytes, so content is untouched) guarantees the fs
        // timestamp clock has advanced even on coarse-granularity
        // filesystems.
        let original_mtime = std::fs::metadata(root.join("src/foo.rs"))
            .and_then(|metadata| metadata.modified())
            .map_err(|err| format!("stat mtime: {err}"))?;
        wait_for_ctime_tick(&root.join("src/foo.rs"))?;
        write_file(
            &root.join("src/foo.rs"),
            "pub fn discount(amount: i32, threshold: i32) -> bool { amount <= threshold }\n",
        )?;
        let file = std::fs::File::options()
            .write(true)
            .open(root.join("src/foo.rs"))
            .map_err(|err| format!("open for set_modified: {err}"))?;
        file.set_modified(original_mtime)
            .map_err(|err| format!("set_modified: {err}"))?;

        let rerun = inventory_classified_seams_at(&root)?;
        if rerun.is_empty() {
            return Err(
                "mtime-preserving rewrite must invalidate the fingerprint via ctime and recompute"
                    .into(),
            );
        }
        let new_key = workspace_cache_key_at_with_config(&root, &RiprConfig::default())?;
        if new_key == cold_key {
            return Err(
                "mtime-preserving rewrite must produce a new cache key on unix (ctime changed)"
                    .into(),
            );
        }

        let _ = std::fs::remove_dir_all(&root);
        Ok(())
    }

    #[test]
    fn fallible_literal_full_and_compact_warm_caches_invalidate_changed_inputs()
    -> Result<(), String> {
        // The stored distinct payload is served warm only under one effective
        // seam limit: a concurrent pilot or repair test moving the cap would
        // key the reader differently and force a cold pass (#12421).
        let _seam_limit_mutators = hold_seam_limit_mutators();
        use crate::analysis::seams::SeamGripClass;
        let fixture = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../fixtures/owner_return_pin_fallible_literal/input");
        let config = RiprConfig::default();
        for mutation in ["replacement", "inverted"] {
            let root = make_tempdir(&format!("fallible-warm-{mutation}"))?;
            for file in [
                "Cargo.toml",
                "Cargo.lock",
                "src/lib.rs",
                "src/test_support.rs",
            ] {
                let source =
                    std::fs::read_to_string(fixture.join(file)).map_err(|e| e.to_string())?;
                write_file(&root.join(file), &source)?;
            }
            assert!(
                crate::analysis::workspace::verified_anyhow_identity(&root).is_some(),
                "environment gap, not a source regression: prepare canonical fixture dependencies first with `cargo xtask goldens prepare` (or cargo fetch --locked --manifest-path fixtures/owner_return_pin_fallible_literal/input/Cargo.toml; same CARGO_HOME)"
            );
            let full = inventory_classified_seams_at(&root)?;
            let compact = inventory_compact_classified_seams_at_with_config(&root, &config)?;
            for inventory in [&full, &compact] {
                let answer = inventory
                    .iter()
                    .filter(|s| s.seam.owner() == "src/lib.rs::answer")
                    .collect::<Vec<_>>();
                assert_eq!(answer.len(), 1, "exact nonempty owner subject");
                assert_eq!(answer[0].class, SeamGripClass::StronglyGripped);
            }
            let key = workspace_cache_key_at_with_config(&root, &config)?;
            let full_cache = RepoSeamFactCache::at(&root);
            let compact_cache = RepoSeamFactCache::at_compact_classified(&root);
            for cache in [&full_cache, &compact_cache] {
                assert!(matches!(
                    cache.load_classified_seams_with_fallback(&key),
                    CacheLoad::Hit(_)
                ));
                cache.store_classified_seams_with_limit(&key, &[], None, 10)?;
            }
            // A distinct writer payload demonstrates both actual warm readers
            // serve the cached entry, rather than merely repeating a cold pass.
            assert!(inventory_classified_seams_at(&root)?.is_empty());
            assert!(inventory_compact_classified_seams_at_with_config(&root, &config)?.is_empty());
            // Repo grip uses its separate, existing oracle heuristic. Cache
            // currentness must be checked independently of that classification:
            // use a distinct cached class that no cold run here produces.
            let mut marked_full = full.clone();
            let mut marked_compact = compact.clone();
            for item in marked_full.iter_mut().chain(marked_compact.iter_mut()) {
                item.class = SeamGripClass::Intentional;
            }
            full_cache.store_classified_seams_with_limit(&key, &marked_full, None, 10)?;
            compact_cache.store_classified_seams_with_limit(&key, &marked_compact, None, 10)?;
            for inventory in [
                inventory_classified_seams_at(&root)?,
                inventory_compact_classified_seams_at_with_config(&root, &config)?,
            ] {
                assert!(
                    inventory
                        .iter()
                        .all(|s| s.class == SeamGripClass::Intentional)
                );
                assert_eq!(inventory.len(), 1, "actual marked warm entry");
            }
            if mutation == "replacement" {
                write_file(
                    &root.join(".cargo/config.toml"),
                    "[source.crates-io]\nreplace-with='fake'\n[source.fake]\ndirectory='vendor'\n",
                )?;
            } else {
                let file = root.join("src/test_support.rs");
                let source = std::fs::read_to_string(&file).map_err(|e| e.to_string())?;
                write_file(&file, &source.replace("actual == 7", "actual == 8"))?;
            }
            assert_ne!(key, workspace_cache_key_at_with_config(&root, &config)?);
            for inventory in [
                inventory_classified_seams_at(&root)?,
                inventory_compact_classified_seams_at_with_config(&root, &config)?,
            ] {
                let answer = inventory
                    .iter()
                    .filter(|s| s.seam.owner() == "src/lib.rs::answer")
                    .collect::<Vec<_>>();
                assert_eq!(answer.len(), 1, "mutation still analyzed");
                assert_ne!(
                    answer[0].class,
                    SeamGripClass::Intentional,
                    "{mutation}: stale marked cache entry"
                );
            }
            std::fs::remove_dir_all(&root).map_err(|e| e.to_string())?;
        }
        Ok(())
    }

    /// Render a classified-seam inventory as comparable bytes. `ClassifiedSeam`
    /// has no `PartialEq`, and the serialized form is what the cache itself
    /// stores, so comparing it compares the thing a warm run would serve.
    fn rendered_inventory(seams: &[ClassifiedSeam]) -> Result<String, String> {
        serde_json::to_string(seams).map_err(|err| format!("encode inventory: {err}"))
    }

    /// The acceptance discriminator for #3848, run end to end on the analysis
    /// result rather than on the cache key.
    ///
    /// A changed cache key and a non-empty rerun are both weaker than the
    /// property that matters. What has to hold is that a warm run over an
    /// edited corpus produces **exactly what a cold run over that same edited
    /// corpus produces** — anything else is stale semantic reuse wearing a
    /// fresh key. The edit is the one that defeats a stat-only signature:
    /// identical byte length, modification time restored afterwards, which is
    /// what `rsync -a` and `cp --preserve=timestamps` leave behind.
    ///
    /// The assertion is deliberately platform-neutral, because the two
    /// platforms reach it by different routes and both routes must land here:
    /// unix invalidates the signature through the inode change time, and a
    /// platform with no content-change witness refuses to sign at all and
    /// recomputes (#3848). This test cannot tell those apart, and does not try
    /// to — it states the consequence they must share. Which mechanism ran on
    /// which platform is `corpus_fingerprint`'s own contract, locked
    /// separately, and native-platform identity belongs to the Windows
    /// evidence packet, not here.
    fn equal_length_timestamp_restored_edit_replays_a_cold_run(
        label: &str,
        relative: &str,
        fixed: &[(&str, &str)],
        before: &str,
        after: &str,
    ) -> Result<(), String> {
        // The cold/warm comparison reads the effective seam limit twice; hold
        // the cap mutators so a concurrent pilot or repair test cannot move
        // it between the reads (#12421).
        let _seam_limit_mutators = hold_seam_limit_mutators();
        if before.len() != after.len() {
            return Err(format!(
                "{label}: the edit must preserve byte length to be the stale-reuse case ({} vs {})",
                before.len(),
                after.len()
            ));
        }

        // An independent cold run over the edited corpus, in its own root, so
        // the expected value is never produced by the machinery under test.
        let cold_root = make_tempdir(&format!("{label}-cold-after"))?;
        for (path, content) in fixed {
            write_file(&cold_root.join(path), content)?;
        }
        write_file(&cold_root.join(relative), after)?;
        let cold_after = rendered_inventory(&inventory_classified_seams_at(&cold_root)?)?;

        let root = make_tempdir(&format!("{label}-warm"))?;
        for (path, content) in fixed {
            write_file(&root.join(path), content)?;
        }
        write_file(&root.join(relative), before)?;
        let cold_before = rendered_inventory(&inventory_classified_seams_at(&root)?)?;
        if cold_before == cold_after {
            return Err(format!(
                "{label}: the two corpora classify identically, so the equality below \
                 would hold even under stale reuse; this is not a discriminator"
            ));
        }

        // Second run over the unedited corpus: this is what stores the
        // fingerprint -> content-hash mapping the edit then has to defeat.
        let _ = inventory_classified_seams_at(&root)?;

        let edited = root.join(relative);
        let original_mtime = std::fs::metadata(&edited)
            .and_then(|metadata| metadata.modified())
            .map_err(|err| format!("{label}: stat mtime: {err}"))?;
        let original_len = std::fs::metadata(&edited)
            .map(|metadata| metadata.len())
            .map_err(|err| format!("{label}: stat len: {err}"))?;
        // Identical bytes, so content is untouched; this only guarantees the
        // filesystem timestamp clock has advanced before the real edit, which
        // coarse-granularity filesystems otherwise hide.
        #[cfg(unix)]
        wait_for_ctime_tick(&edited)?;
        write_file(&edited, after)?;
        let handle = std::fs::File::options()
            .write(true)
            .open(&edited)
            .map_err(|err| format!("{label}: open for set_modified: {err}"))?;
        handle
            .set_modified(original_mtime)
            .map_err(|err| format!("{label}: set_modified: {err}"))?;
        drop(handle);

        // Assert the observed filesystem state really is the trap, rather than
        // assuming the rewrite and the restore both took effect.
        let observed =
            std::fs::metadata(&edited).map_err(|err| format!("{label}: re-stat: {err}"))?;
        if observed.len() != original_len {
            return Err(format!(
                "{label}: the edit must preserve length on disk ({} vs {original_len})",
                observed.len()
            ));
        }
        if observed
            .modified()
            .map_err(|err| format!("{label}: re-stat mtime: {err}"))?
            != original_mtime
        {
            return Err(format!("{label}: the edit must restore mtime on disk"));
        }

        let warm_after_edit = rendered_inventory(&inventory_classified_seams_at(&root)?)?;
        if warm_after_edit != cold_after {
            return Err(format!(
                "{label}: #3848 stale semantic reuse — a warm run after an \
                 equal-length, mtime-restored edit did not reproduce the cold \
                 run over the same corpus"
            ));
        }

        let _ = std::fs::remove_dir_all(&root);
        let _ = std::fs::remove_dir_all(&cold_root);
        Ok(())
    }

    #[test]
    fn source_only_equal_length_timestamp_restored_edit_replays_a_cold_run() -> Result<(), String> {
        equal_length_timestamp_restored_edit_replays_a_cold_run(
            "source-only",
            "src/foo.rs",
            &[],
            "pub fn discount(amount: i32, threshold: i32) -> bool { amount >= threshold }\n",
            "pub fn discount(amount: i32, threshold: i32) -> bool { amount <= threshold }\n",
        )
    }

    #[test]
    fn test_only_equal_length_timestamp_restored_edit_replays_a_cold_run() -> Result<(), String> {
        equal_length_timestamp_restored_edit_replays_a_cold_run(
            "test-only",
            "tests/discount_test.rs",
            &[(
                "src/foo.rs",
                "pub fn discount(amount: i32, threshold: i32) -> bool { amount >= threshold }\n",
            )],
            "#[test]\nfn discounts() { assert!(crate::discount(9, 4)); }\n",
            "#[test]\nfn discounts() { assert!(crate::discount(4, 9)); }\n",
        )
    }

    #[test]
    fn fingerprint_cached_workspace_key_rebuilds_key_from_stored_hash() -> Result<(), String> {
        let root = make_tempdir("fingerprint-key-hit")?;
        let content =
            "pub fn discount(amount: i32, threshold: i32) -> bool { amount >= threshold }\n";
        let relative = PathBuf::from("src/foo.rs");
        write_file(&root.join(&relative), content)?;
        // The helper only ever receives an already-computed signature, so
        // key rebuilding does not depend on this value. Using a literal
        // keeps the property under test on platforms that produce no
        // signature at all (#3848).
        let fingerprint = "0123456789abcdef";
        let content_hash = files_content_hash(&[(relative.clone(), content.as_bytes().to_vec())]);
        RepoCorpusFingerprintCache::at(&root)
            .store(&root, fingerprint, &content_hash)
            .map_err(|err| format!("store fingerprint mapping: {err}"))?;
        // Change the on-disk bytes after storing the mapping. The helper only
        // receives the already-computed fingerprint, so returning the stored
        // hash proves this fast path does not re-read the corpus.
        let changed_content =
            "pub fn discount(amount: i32, threshold: i32) -> bool { amount <= threshold }\n";
        write_file(&root.join(&relative), changed_content)?;

        let inputs = workspace_key_inputs(&root, &RiprConfig::default());
        let key = fingerprint_cached_workspace_key(&root, &inputs, Some(fingerprint))
            .ok_or("stored fingerprint should rebuild a cache key")?;
        (key.files_content_hash == content_hash)
            .then_some(())
            .ok_or("reconstructed key must reuse the stored content hash")?;
        fingerprint_cached_workspace_key(&root, &inputs, Some("missing-fingerprint"))
            .is_none()
            .then_some(())
            .ok_or("unknown fingerprint mapping must fail closed to the content-read path")?;
        // The production state on a platform with no content-change
        // witness (#3848): no signature at all must fail closed to the
        // content-read path, never to a mapping stored by an older build.
        fingerprint_cached_workspace_key(&root, &inputs, None)
            .is_none()
            .then_some(())
            .ok_or("absent fingerprint must fail closed to the content-read path")?;

        let _ = std::fs::remove_dir_all(&root);
        Ok(())
    }

    #[test]
    fn no_impact_fallback_reason_vocabulary_is_stable() {
        // The traced `no_impact_fallback_<reason>` statuses are
        // observability contract: pin the exact vocabulary.
        let reasons = [
            (
                NoImpactFallbackReason::ChangedRustSource,
                "changed_rust_source",
            ),
            (
                NoImpactFallbackReason::ChangedTestOrHarness,
                "changed_test_or_harness",
            ),
            (
                NoImpactFallbackReason::ChangedManifestOrConfig,
                "changed_manifest_or_config",
            ),
            (
                NoImpactFallbackReason::ChangedSourceRoleAuthority,
                "changed_source_role_authority",
            ),
            (
                NoImpactFallbackReason::UnsupportedOrUnprovenChangeIdentity,
                "unsupported_or_unproven_change_identity",
            ),
            (
                NoImpactFallbackReason::MissingFingerprintMapping,
                "missing_fingerprint_mapping",
            ),
            (
                NoImpactFallbackReason::IncompatibleWorkspaceIdentity,
                "incompatible_workspace_identity",
            ),
            (NoImpactFallbackReason::CorruptMetadata, "corrupt_metadata"),
            (
                NoImpactFallbackReason::CorpusChangedDuringResolution,
                "corpus_changed_during_resolution",
            ),
        ];
        for (reason, expected) in reasons {
            assert_eq!(reason.as_str(), expected, "fallback reason {reason:?}");
        }
    }

    fn no_impact_layout(root: &Path) -> Result<(), String> {
        write_file(
            &root.join("Cargo.toml"),
            "[package]\nname = 'no-impact-fixture'\nversion = '0.1.0'\n\n[workspace]\n",
        )?;
        write_file(
            &root.join("src/lib.rs"),
            "pub fn discount(amount: i32, threshold: i32) -> bool {\n    amount >= threshold\n}\n",
        )?;
        write_file(&root.join("docs/notes.md"), "# notes\n")?;
        Ok(())
    }

    fn no_impact_eligibility(
        root: &Path,
        config: &RiprConfig,
        changed: &[&str],
    ) -> Result<Option<NoImpactFallbackReason>, String> {
        let rust_files = scan_corpus_fingerprint(root, config)?.analyzable;
        let context =
            production_role_context(root, config, rust_files.iter().map(PathBuf::as_path));
        let changed_files: Vec<PathBuf> = changed.iter().map(PathBuf::from).collect();
        Ok(no_impact_changed_path_fallback(
            &changed_files,
            &rust_files,
            config,
            &context,
        ))
    }

    #[test]
    fn no_impact_docs_only_change_is_eligible() -> Result<(), String> {
        let root = make_tempdir("no-impact-docs")?;
        no_impact_layout(&root)?;
        let config = RiprConfig::default();
        let eligible = no_impact_eligibility(
            &root,
            &config,
            &[
                "docs/notes.md",
                "README.md",
                ".github/workflows/ci.yml",
                "editors/vscode/package.json",
                "scripts/check.py",
            ],
        )?;
        if eligible.is_some() {
            return Err(format!(
                "documentation and non-Rust changes must be no-impact eligible, got {eligible:?}"
            ));
        }
        let _ = std::fs::remove_dir_all(&root);
        Ok(())
    }

    #[test]
    fn no_impact_production_source_change_falls_back() -> Result<(), String> {
        let root = make_tempdir("no-impact-prod")?;
        no_impact_layout(&root)?;
        let config = RiprConfig::default();
        let reason = no_impact_eligibility(&root, &config, &["src/lib.rs"])?;
        if reason != Some(NoImpactFallbackReason::ChangedRustSource) {
            return Err(format!(
                "production source change must fall back as changed_rust_source, got {reason:?}"
            ));
        }
        let _ = std::fs::remove_dir_all(&root);
        Ok(())
    }

    #[test]
    fn no_impact_test_source_change_falls_back() -> Result<(), String> {
        let root = make_tempdir("no-impact-test")?;
        no_impact_layout(&root)?;
        write_file(
            &root.join("tests/contract.rs"),
            "#[test]\nfn reserves() {}\n",
        )?;
        let config = RiprConfig::default();
        let reason = no_impact_eligibility(&root, &config, &["tests/contract.rs"])?;
        if reason != Some(NoImpactFallbackReason::ChangedTestOrHarness) {
            return Err(format!(
                "test source change must fall back as changed_test_or_harness, got {reason:?}"
            ));
        }
        let _ = std::fs::remove_dir_all(&root);
        Ok(())
    }

    #[test]
    fn no_impact_manifest_and_config_changes_fall_back() -> Result<(), String> {
        let root = make_tempdir("no-impact-manifest")?;
        no_impact_layout(&root)?;
        let config = RiprConfig::default();
        for changed in [
            "Cargo.toml",
            "Cargo.lock",
            "rust-toolchain.toml",
            "ripr.toml",
            ".ripr/test_intent.toml",
            ".ripr/suppressions.toml",
            ".cargo/config.toml",
        ] {
            let reason = no_impact_eligibility(&root, &config, &[changed])?;
            if reason != Some(NoImpactFallbackReason::ChangedManifestOrConfig) {
                return Err(format!(
                    "{changed} must fall back as changed_manifest_or_config, got {reason:?}"
                ));
            }
        }
        let _ = std::fs::remove_dir_all(&root);
        Ok(())
    }

    #[test]
    fn no_impact_uppercase_rs_never_slips_past_as_docs() -> Result<(), String> {
        let root = make_tempdir("no-impact-rs-case")?;
        no_impact_layout(&root)?;
        let config = RiprConfig::default();
        let reason = no_impact_eligibility(&root, &config, &["docs/NOTES.RS"])?;
        if reason != Some(NoImpactFallbackReason::ChangedRustSource) {
            return Err(format!(
                "uppercase .RS must fall back as changed_rust_source, got {reason:?}"
            ));
        }
        let _ = std::fs::remove_dir_all(&root);
        Ok(())
    }

    #[test]
    fn no_impact_deleted_declared_test_target_falls_back_with_authority_reason()
    -> Result<(), String> {
        let root = make_tempdir("no-impact-declared")?;
        // The manifest declares the target but the file is absent
        // (deleted): no longer in the corpus, yet its role authority
        // moved.
        write_file(
            &root.join("Cargo.toml"),
            "[package]\nname = 'no-impact-fixture'\nversion = '0.1.0'\n\n[workspace]\n\n[[test]]\nname = 'mimic'\npath = 'tests/mimic.rs'\n",
        )?;
        write_file(
            &root.join("src/lib.rs"),
            "pub fn discount(amount: i32, threshold: i32) -> bool {\n    amount >= threshold\n}\n",
        )?;
        let config = RiprConfig::default();
        let reason = no_impact_eligibility(&root, &config, &["tests/mimic.rs"])?;
        if reason != Some(NoImpactFallbackReason::ChangedSourceRoleAuthority) {
            return Err(format!(
                "deleted declared test target must fall back as changed_source_role_authority, got {reason:?}"
            ));
        }
        let _ = std::fs::remove_dir_all(&root);
        Ok(())
    }

    #[test]
    fn no_impact_registered_harness_change_falls_back() -> Result<(), String> {
        let root = make_tempdir("no-impact-harness")?;
        no_impact_layout(&root)?;
        // The registered harness target is deleted: absent from the
        // corpus, but the raw registration still names it a harness.
        let config = crate::config::tests_only_parse(
            r#"[analysis]
[[analysis.test_harnesses]]
registration_id = "mimic"
target = "tests/mimic.rs"
kind = "custom_harness"
adapter = "libtest_mimic_v1"
marker = "libtest_mimic::Trial"
"#,
        )
        .map_err(|error| format!("fixture config parses: {error}"))?;
        let reason = no_impact_eligibility(&root, &config, &["tests/mimic.rs"])?;
        if reason != Some(NoImpactFallbackReason::ChangedTestOrHarness) {
            return Err(format!(
                "registered harness change must fall back as changed_test_or_harness, got {reason:?}"
            ));
        }
        let _ = std::fs::remove_dir_all(&root);
        Ok(())
    }

    #[test]
    fn no_impact_named_owner_falls_back_before_any_filesystem_probe() -> Result<(), String> {
        // Owners are checked before corpus discovery: even an
        // absent root must report the owner reason, never a scan
        // error.
        let root = PathBuf::from("ripr-no-impact-absent-root");
        let config = RiprConfig::default();
        let outcome = try_no_impact_fast_path(&root, &config, &[], &["crate::discount".to_owned()]);
        match outcome {
            Ok(NoImpactOutcome::Declined(NoImpactFallbackReason::ChangedRustSource)) => Ok(()),
            other => Err(format!(
                "named owner must decline as changed_rust_source, got {}",
                match other {
                    Ok(NoImpactOutcome::Fast(_)) => "fast path".to_owned(),
                    Ok(NoImpactOutcome::Declined(reason)) => reason.as_str().to_owned(),
                    Err(error) => format!("error {error}"),
                }
            )),
        }
    }

    #[test]
    fn no_impact_missing_tree_reports_discovery_error() -> Result<(), String> {
        let root = PathBuf::from("ripr-no-impact-absent-root");
        let config = RiprConfig::default();
        match try_no_impact_fast_path(&root, &config, &[], &[]) {
            Err(_) => Ok(()),
            Ok(_) => Err("absent root must propagate the discovery error".to_owned()),
        }
    }

    #[cfg(not(unix))]
    #[test]
    fn no_impact_fast_path_without_change_witness_falls_back() -> Result<(), String> {
        // Issue #3848: no stat field on this platform witnesses every
        // content write, so the fast path can never engage here.
        let root = make_tempdir("no-impact-no-witness")?;
        no_impact_layout(&root)?;
        let config = RiprConfig::default();
        let outcome =
            try_no_impact_fast_path(&root, &config, &[PathBuf::from("docs/notes.md")], &[]);
        match outcome {
            Ok(NoImpactOutcome::Declined(
                NoImpactFallbackReason::UnsupportedOrUnprovenChangeIdentity,
            )) => Ok(()),
            other => Err(format!(
                "platform without a change witness must decline as unsupported_or_unproven_change_identity, got {}",
                match other {
                    Ok(NoImpactOutcome::Fast(_)) => "fast path".to_owned(),
                    Ok(NoImpactOutcome::Declined(reason)) => reason.as_str().to_owned(),
                    Err(error) => format!("error {error}"),
                }
            )),
        }
    }

    #[cfg(unix)]
    #[test]
    fn no_impact_warm_docs_diff_returns_empty_inventory_with_exact_identity() -> Result<(), String>
    {
        let _seam_limit_mutators = hold_seam_limit_mutators();
        let root = make_tempdir("no-impact-warm")?;
        no_impact_layout(&root)?;
        let config = RiprConfig::default();
        let changed = vec![PathBuf::from("docs/notes.md")];
        // A full-inventory key run populates the fingerprint mapping
        // for the next call (the scoped route itself never stores;
        // the fast path stays purely opportunistic).
        workspace_cache_key_at_with_config(&root, &config)?;
        let full = inventory_diff_scoped_classified_seams_inner(
            &root,
            &config,
            DiffScopeInputs::canonical(&changed, &[]),
            false,
            None,
            None,
        )?;
        if !full.classified.is_empty() {
            return Err("docs-only diff must classify no seams on the full path".to_owned());
        }
        let outcome = try_no_impact_fast_path(&root, &config, &changed, &[])?;
        let fast = match outcome {
            NoImpactOutcome::Fast(inventory) => inventory,
            NoImpactOutcome::Declined(reason) => {
                return Err(format!(
                    "warm docs-only diff must take the fast path, got fallback {}",
                    reason.as_str()
                ));
            }
        };
        if !fast.classified.is_empty()
            || !fast.scoped_production_files.is_empty()
            || !fast.changed_production_files.is_empty()
            || !fast.immediate_caller_files.is_empty()
        {
            return Err("fast path must return empty seam and file sets".to_owned());
        }
        if fast.workspace_cache_key != full.workspace_cache_key {
            return Err(
                "fast path workspace key must be byte-identical to the full path".to_owned(),
            );
        }
        if fast.total_rust_files != full.total_rust_files
            || fast.total_production_files != full.total_production_files
        {
            return Err(format!(
                "fast path totals ({}/{}) must match the full path ({}/{})",
                fast.total_rust_files,
                fast.total_production_files,
                full.total_rust_files,
                full.total_production_files
            ));
        }
        if fast.file_fact_cache.hits != 0
            || fast.file_fact_cache.misses != 0
            || fast.file_fact_cache.corrupt_ignored != 0
            || fast.file_fact_cache.stores != 0
            || fast.file_fact_cache.store_errors != 0
            || !fast.file_fact_cache.invalidated_files.is_empty()
            || !fast.file_fact_cache.store_failures.is_empty()
            || fast.file_fact_cache.store_failures_dropped != 0
        {
            return Err("fast path must report explicit zero work counters".to_owned());
        }
        let _ = std::fs::remove_dir_all(&root);
        Ok(())
    }

    /// Apply `mode` to `path` and wait until the filesystem has recorded the
    /// change in the inode's ctime.
    ///
    /// An inode timestamp can be written from a coarse clock, so a permission
    /// change that lands in the same filesystem timestamp tick as the write
    /// before it leaves the recorded ctime unchanged. A witness that reads the
    /// ctime cannot see such a change at all, so the change has to be visible
    /// in the recorded timestamp before the witness is asked about it.
    #[cfg(unix)]
    fn set_permissions_and_wait_for_recorded_ctime(
        path: &std::path::Path,
        mode: u32,
    ) -> Result<(), String> {
        use std::os::unix::fs::{MetadataExt, PermissionsExt};
        let before =
            std::fs::metadata(path).map_err(|err| format!("stat before chmod: {err}"))?;
        let before_ctime = (before.ctime(), before.ctime_nsec());
        std::fs::set_permissions(path, std::fs::Permissions::from_mode(mode))
            .map_err(|err| format!("chmod {mode:o}: {err}"))?;
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
        loop {
            let now =
                std::fs::metadata(path).map_err(|err| format!("stat after chmod: {err}"))?;
            if (now.ctime(), now.ctime_nsec()) != before_ctime {
                return Ok(());
            }
            if std::time::Instant::now() >= deadline {
                return Err(format!(
                    "chmod {mode:o} did not move the recorded ctime within 5s"
                ));
            }
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
    }

    #[cfg(unix)]
    #[test]
    fn no_impact_permission_only_change_declines_missing_mapping() -> Result<(), String> {
        let _seam_limit_mutators = hold_seam_limit_mutators();
        use std::os::unix::fs::PermissionsExt;
        let root = make_tempdir("no-impact-unreadable")?;
        no_impact_layout(&root)?;
        let config = RiprConfig::default();
        let changed = vec![PathBuf::from("docs/notes.md")];
        // Populate the mapping while the corpus is readable (via the
        // full-inventory key route, the mapping's writer).
        workspace_cache_key_at_with_config(&root, &config)?;
        // Revoke all content access to the Rust sources. Manifest and
        // directory reads stay permitted; only file bytes are denied.
        // chmod bumps ctime, so the stat witness no longer matches the
        // stored mapping even though the bytes are identical: the fast
        // path must decline rather than pair the key with a corpus no
        // stored fingerprint witnesses (issue #3848).
        let source = root.join("src/lib.rs");
        set_permissions_and_wait_for_recorded_ctime(&source, 0o000)?;
        let outcome = try_no_impact_fast_path(&root, &config, &changed, &[]);
        // Restore before asserting so the temp dir cleans up.
        std::fs::set_permissions(&source, std::fs::Permissions::from_mode(0o644))
            .map_err(|err| format!("restore source permissions: {err}"))?;
        match outcome {
            Ok(NoImpactOutcome::Declined(NoImpactFallbackReason::MissingFingerprintMapping)) => {
                Ok(())
            }
            Ok(NoImpactOutcome::Declined(reason)) => Err(format!(
                "permission-only change must decline as missing_fingerprint_mapping, got {}",
                reason.as_str()
            )),
            Ok(NoImpactOutcome::Fast(_)) => {
                Err("permission-only change must not take the fast path: ctime moved".to_owned())
            }
            Err(error) => Err(format!(
                "permission-only change must decline, not error: {error}"
            )),
        }?;
        let _ = std::fs::remove_dir_all(&root);
        Ok(())
    }

    #[cfg(unix)]
    #[test]
    fn no_impact_cold_cache_falls_back_with_mapping_reason() -> Result<(), String> {
        let root = make_tempdir("no-impact-cold")?;
        no_impact_layout(&root)?;
        let config = RiprConfig::default();
        let outcome =
            try_no_impact_fast_path(&root, &config, &[PathBuf::from("docs/notes.md")], &[])?;
        match outcome {
            NoImpactOutcome::Declined(NoImpactFallbackReason::MissingFingerprintMapping) => Ok(()),
            NoImpactOutcome::Declined(reason) => Err(format!(
                "cold cache must decline as missing_fingerprint_mapping, got {}",
                reason.as_str()
            )),
            NoImpactOutcome::Fast(_) => Err("cold cache must not take the fast path".to_owned()),
        }?;
        let _ = std::fs::remove_dir_all(&root);
        Ok(())
    }

    #[cfg(unix)]
    fn no_impact_fingerprint_entries(root: &Path) -> Result<Vec<PathBuf>, String> {
        let dir = root
            .join("target")
            .join("ripr")
            .join("cache")
            .join("repo-corpus-fingerprint")
            .join(crate::analysis::seam_cache::CORPUS_FINGERPRINT_CACHE_SCHEMA_VERSION);
        list_entries(&dir)
    }

    #[cfg(unix)]
    #[test]
    fn no_impact_corrupt_mapping_falls_back() -> Result<(), String> {
        let _seam_limit_mutators = hold_seam_limit_mutators();
        let root = make_tempdir("no-impact-corrupt")?;
        no_impact_layout(&root)?;
        let config = RiprConfig::default();
        let changed = vec![PathBuf::from("docs/notes.md")];
        // Warm the mapping through its writer (the full-inventory key
        // route); the scoped route never stores.
        workspace_cache_key_at_with_config(&root, &config)?;
        let entries = no_impact_fingerprint_entries(&root)?;
        if entries.len() != 1 {
            return Err(format!(
                "expected exactly 1 fingerprint mapping, got {}",
                entries.len()
            ));
        }
        std::fs::write(&entries[0], b"{not valid json")
            .map_err(|err| format!("corrupt mapping: {err}"))?;
        let outcome = try_no_impact_fast_path(&root, &config, &changed, &[])?;
        match outcome {
            NoImpactOutcome::Declined(NoImpactFallbackReason::CorruptMetadata) => Ok(()),
            NoImpactOutcome::Declined(reason) => Err(format!(
                "corrupt mapping must decline as corrupt_metadata, got {}",
                reason.as_str()
            )),
            NoImpactOutcome::Fast(_) => {
                Err("corrupt mapping must not take the fast path".to_owned())
            }
        }?;
        let _ = std::fs::remove_dir_all(&root);
        Ok(())
    }

    #[cfg(unix)]
    #[test]
    fn same_key_fingerprint_payload_edit_declines_and_rehashes_source_truth() -> Result<(), String>
    {
        let _seam_limit_mutators = hold_seam_limit_mutators();
        let root = std::env::temp_dir().join(format!("ripr-inv-integrity-{}", unique_suffix()));
        std::fs::create_dir(&root).map_err(|err| err.to_string())?;
        struct OwnedRoot(PathBuf);
        impl Drop for OwnedRoot {
            fn drop(&mut self) {
                let _ = std::fs::remove_dir_all(&self.0);
            }
        }
        let _owned = OwnedRoot(root.clone());
        no_impact_layout(&root)?;
        let config = RiprConfig::default();
        let changed = vec![PathBuf::from("docs/notes.md")];
        let cold = inventory_diff_scoped_classified_seams_inner(
            &root,
            &config,
            DiffScopeInputs::canonical(&changed, &[]),
            false,
            None,
            None,
        )?;
        if cold.total_rust_files == 0 || cold.total_production_files == 0 {
            return Err(
                "fingerprint consumer fixture must contain production Rust source".to_owned(),
            );
        }
        // Scoped cold inventory does not write fingerprint mappings; seed its actual producer.
        let produced_key = workspace_cache_key_at_with_config(&root, &config)?;
        if produced_key != cold.workspace_cache_key {
            return Err("actual fingerprint producer must match cold source identity".to_owned());
        }
        if !matches!(
            try_no_impact_fast_path(&root, &config, &changed, &[])?,
            NoImpactOutcome::Fast(_)
        ) {
            return Err(
                "actual-writer mapping must yield a warm canonical hit before tamper".to_owned(),
            );
        }
        let entries = no_impact_fingerprint_entries(&root)?;
        if entries.len() != 1 {
            return Err("expected one actual-writer fingerprint entry".to_owned());
        }
        let entry = entries.first().ok_or("missing mapping")?;
        let mut edited: serde_json::Value =
            serde_json::from_slice(&std::fs::read(entry).map_err(|err| err.to_string())?)
                .map_err(|err| err.to_string())?;
        let original = edited.clone();
        *edited
            .get_mut("files_content_hash")
            .ok_or("missing aggregate hash")? =
            serde_json::Value::String("fabricated-content-hash".to_owned());
        for (key, value) in original.as_object().ok_or("mapping must be object")? {
            if key != "files_content_hash" && edited.get(key) != Some(value) {
                return Err("must preserve mapping identity/digest".to_owned());
            }
        }
        std::fs::write(
            entry,
            serde_json::to_vec(&edited).map_err(|err| err.to_string())?,
        )
        .map_err(|err| err.to_string())?;
        if !matches!(
            try_no_impact_fast_path(&root, &config, &changed, &[])?,
            NoImpactOutcome::Declined(NoImpactFallbackReason::CorruptMetadata)
        ) {
            return Err(
                "valid-JSON mapping corruption must decline canonical fast path".to_owned(),
            );
        }
        let recovered = inventory_diff_scoped_classified_seams_inner(
            &root,
            &config,
            DiffScopeInputs::canonical(&changed, &[]),
            true,
            None,
            None,
        )?;
        if recovered.workspace_cache_key != cold.workspace_cache_key
            || recovered.total_rust_files != cold.total_rust_files
            || recovered.total_production_files != cold.total_production_files
            || serde_json::to_vec(&recovered.classified).map_err(|err| err.to_string())?
                != serde_json::to_vec(&cold.classified).map_err(|err| err.to_string())?
        {
            return Err(
                "fallback must rehash actual source and preserve complete cold evidence".to_owned(),
            );
        }
        let repaired_key = workspace_cache_key_at_with_config(&root, &config)?;
        if repaired_key != cold.workspace_cache_key
            || !matches!(
                try_no_impact_fast_path(&root, &config, &changed, &[])?,
                NoImpactOutcome::Fast(_)
            )
        {
            return Err(
                "actual producer must repair the mapping for a subsequent warm hit".to_owned(),
            );
        }
        eprintln!(
            "fingerprint consumer stimulus: rust_files={} production_files={} mappings={}",
            cold.total_rust_files,
            cold.total_production_files,
            entries.len()
        );
        Ok(())
    }

    #[cfg(unix)]
    #[test]
    fn no_impact_foreign_root_mapping_falls_back_incompatible() -> Result<(), String> {
        let _seam_limit_mutators = hold_seam_limit_mutators();
        let root = make_tempdir("no-impact-foreign")?;
        no_impact_layout(&root)?;
        let config = RiprConfig::default();
        let changed = vec![PathBuf::from("docs/notes.md")];
        // Warm the mapping through its writer (the full-inventory key
        // route); the scoped route never stores.
        workspace_cache_key_at_with_config(&root, &config)?;
        let entries = no_impact_fingerprint_entries(&root)?;
        if entries.len() != 1 {
            return Err(format!(
                "expected exactly 1 fingerprint mapping, got {}",
                entries.len()
            ));
        }
        // Retarget the entry at another workspace root: the entry
        // decodes but its root identity no longer matches.
        let bytes = std::fs::read(&entries[0]).map_err(|err| format!("read mapping: {err}"))?;
        let mut envelope: serde_json::Value =
            serde_json::from_slice(&bytes).map_err(|err| format!("parse mapping: {err}"))?;
        envelope["workspace_root_hash"] = serde_json::Value::String("foreign-root".to_owned());
        let rewritten =
            serde_json::to_vec(&envelope).map_err(|err| format!("encode mapping: {err}"))?;
        std::fs::write(&entries[0], rewritten).map_err(|err| format!("rewrite mapping: {err}"))?;
        let outcome = try_no_impact_fast_path(&root, &config, &changed, &[])?;
        match outcome {
            NoImpactOutcome::Declined(NoImpactFallbackReason::IncompatibleWorkspaceIdentity) => {
                Ok(())
            }
            NoImpactOutcome::Declined(reason) => Err(format!(
                "foreign mapping must decline as incompatible_workspace_identity, got {}",
                reason.as_str()
            )),
            NoImpactOutcome::Fast(_) => {
                Err("foreign mapping must not take the fast path".to_owned())
            }
        }?;
        let _ = std::fs::remove_dir_all(&root);
        Ok(())
    }

    #[cfg(unix)]
    #[test]
    fn no_impact_disabled_route_matches_fast_route_modulo_work_counters() -> Result<(), String> {
        let _seam_limit_mutators = hold_seam_limit_mutators();
        // Removal control (issue #3859, control 12): disabling the
        // shortcut preserves output identity; only the measured work
        // counters may grow.
        let root = make_tempdir("no-impact-disabled")?;
        no_impact_layout(&root)?;
        let config = RiprConfig::default();
        let changed = vec![PathBuf::from("docs/notes.md")];
        // Warm the mapping through its writer (the full-inventory key
        // route); the scoped route never stores.
        workspace_cache_key_at_with_config(&root, &config)?;
        let fast = inventory_diff_scoped_classified_seams_inner(
            &root,
            &config,
            DiffScopeInputs::canonical(&changed, &[]),
            true,
            None,
            None,
        )?;
        let full = inventory_diff_scoped_classified_seams_inner(
            &root,
            &config,
            DiffScopeInputs::canonical(&changed, &[]),
            false,
            None,
            None,
        )?;
        // ClassifiedSeam carries evidence payloads without structural
        // equality; compare canonical seam identities instead.
        let seam_ids = |inventory: &ScopedClassifiedSeamInventory| {
            inventory
                .classified
                .iter()
                .map(|entry| entry.seam.id().as_str().to_owned())
                .collect::<Vec<_>>()
        };
        if seam_ids(&fast) != seam_ids(&full)
            || fast.workspace_cache_key != full.workspace_cache_key
            || fast.total_rust_files != full.total_rust_files
            || fast.total_production_files != full.total_production_files
            || fast.scoped_production_files != full.scoped_production_files
            || fast.changed_production_files != full.changed_production_files
            || fast.immediate_caller_files != full.immediate_caller_files
        {
            return Err(
                "disabled route must preserve output identity modulo work counters".to_owned(),
            );
        }
        if fast.file_fact_cache.hits != 0 || fast.file_fact_cache.misses != 0 {
            return Err("fast route must report zero file-fact work".to_owned());
        }
        let _ = std::fs::remove_dir_all(&root);
        Ok(())
    }

    #[test]
    fn no_impact_production_edit_keeps_full_computation_active() -> Result<(), String> {
        // Issue #3859, control 4: a production edit never shortcuts.
        let root = make_tempdir("no-impact-production")?;
        no_impact_layout(&root)?;
        let config = RiprConfig::default();
        let inventory = inventory_diff_scoped_classified_seams_at_with_config(
            &root,
            &config,
            &[PathBuf::from("src/lib.rs")],
            &[],
        )?;
        if inventory.classified.is_empty() {
            return Err("production edit must keep full seam computation active".to_owned());
        }
        let _ = std::fs::remove_dir_all(&root);
        Ok(())
    }

    #[test]
    fn changed_production_files_partition_parsed_from_parser_declined() -> Result<(), String> {
        // #9734: a changed production file the parser declines (nesting
        // budget, non-UTF-8) falls back to lexical facts and yields no seams,
        // so it is reported as declined, never as covered. Unchanged declined
        // files and changed non-production files appear in neither list.
        let root = make_tempdir("covered-declined-partition")?;
        let nested = format!(
            "pub fn deep() {{ {}{} }}\n",
            "{".repeat(400),
            "}".repeat(400)
        );
        write_file(
            &root.join("src/lib.rs"),
            "pub mod ok;\npub mod deep;\npub mod raw;\npub mod stale;\n",
        )?;
        write_file(
            &root.join("src/ok.rs"),
            "pub fn early(n: i32) -> bool { n >= 10 }\n",
        )?;
        write_file(&root.join("src/deep.rs"), &nested)?;
        write_file(&root.join("src/stale.rs"), &nested)?;
        std::fs::write(
            root.join("src/raw.rs"),
            b"pub fn raw(n: i32) -> bool { n >= 3 } // \xff\xfe\n",
        )
        .map_err(|err| format!("write raw.rs: {err}"))?;
        write_file(
            &root.join("tests/boundary.rs"),
            "#[test] fn boundary() { assert!(early(10)); }\n",
        )?;
        let inventory = inventory_diff_scoped_classified_seams_at_with_config(
            &root,
            &RiprConfig::default(),
            &[
                PathBuf::from("src/ok.rs"),
                PathBuf::from("src/deep.rs"),
                PathBuf::from("src/raw.rs"),
                PathBuf::from("tests/boundary.rs"),
            ],
            &[],
        )?;
        let _ = std::fs::remove_dir_all(&root);
        assert_eq!(
            inventory.changed_production_files,
            [PathBuf::from("src/ok.rs")]
        );
        let mut declined = inventory.parser_declined_files.clone();
        declined.sort();
        assert_eq!(
            declined,
            [PathBuf::from("src/deep.rs"), PathBuf::from("src/raw.rs")]
        );
        Ok(())
    }

    #[test]
    fn scoped_sets_match_exactly_one_valid_sibling() -> Result<(), String> {
        // Portable control for the invalid-byte regression below: with
        // ordinary names, scoping one sibling never pulls in the other.
        // Green before and after #6884; it proves the fixture harness.
        let root = make_tempdir("exact-sibling-scope")?;
        no_impact_layout(&root)?;
        write_file(&root.join("src/first.rs"), "pub fn a() -> i32 { 1 }\n")?;
        write_file(&root.join("src/second.rs"), "pub fn b() -> i32 { 2 }\n")?;
        let config = RiprConfig::default();
        let inventory = inventory_diff_scoped_classified_seams_at_with_config(
            &root,
            &config,
            &[PathBuf::from("src/first.rs")],
            &[],
        )?;
        let _ = std::fs::remove_dir_all(&root);
        let names: Vec<_> = inventory
            .changed_production_files
            .iter()
            .filter_map(|path| path.file_name().map(|name| name.to_string_lossy()))
            .collect();
        if names != ["first.rs"] {
            return Err(format!(
                "scope must hold exactly the changed file: {names:?}"
            ));
        }
        Ok(())
    }

    fn bound_seams_layout(root: &Path) -> Result<(), String> {
        write_file(
            &root.join("Cargo.toml"),
            "[package]\nname = 'bound-seams-fixture'\nversion = '0.1.0'\n\n[workspace]\n",
        )?;
        write_file(
            &root.join("src/lib.rs"),
            "pub mod pricing;\npub mod checkout;\npub mod unrelated;\n",
        )?;
        write_file(
            &root.join("src/pricing.rs"),
            "pub fn discounted_total(amount: i32, threshold: i32) -> i32 {\n    if amount >= threshold { amount - 10 } else { amount }\n}\n",
        )?;
        write_file(
            &root.join("src/checkout.rs"),
            "pub fn checkout(amount: i32) -> i32 {\n    if crate::pricing::discounted_total(amount, 100) > 50 { 1 } else { 0 }\n}\n",
        )?;
        write_file(
            &root.join("src/unrelated.rs"),
            "pub fn clamp_low(value: i32) -> i32 {\n    if value > 2 { value } else { 0 }\n}\n",
        )?;
        write_file(
            &root.join("tests/pricing.rs"),
            "#[test]\nfn discounted_total_applies_at_threshold() {\n    assert_eq!(bound_seams_fixture::pricing::discounted_total(100, 100), 90);\n}\n",
        )?;
        Ok(())
    }

    fn seam_file_names(inventory: &ScopedClassifiedSeamInventory) -> BTreeSet<String> {
        inventory
            .classified
            .iter()
            .map(|entry| entry.seam.file().to_string_lossy().replace('\\', "/"))
            .collect()
    }

    /// #9210: the MCP refresh binds seams only to changed findings, so only
    /// changed-file seams may receive evidence even though the caller-file
    /// widening scopes more.
    #[test]
    fn bound_seams_inventory_evaluates_only_seams_that_can_bind() -> Result<(), String> {
        let root = make_tempdir("bound-seams-scope")?;
        bound_seams_layout(&root)?;
        let config = RiprConfig::default();
        let changed = [PathBuf::from("src/pricing.rs")];
        let owners = ["discounted_total".to_string()];

        evaluation_probe::reset();
        let full = inventory_diff_scoped_classified_seams_at_with_config(
            &root, &config, &changed, &owners,
        )?;
        let full_evaluated = evaluation_probe::evaluated();
        evaluation_probe::reset();
        let bound =
            inventory_diff_scoped_bound_seams_at_with_config(&root, &config, &changed, &owners)?;
        let bound_evaluated = evaluation_probe::evaluated();
        let _ = std::fs::remove_dir_all(&root);

        // Fixture premises: the caller widening really scopes the caller file.
        assert!(
            seam_file_names(&full).contains("src/checkout.rs"),
            "fixture must scope the caller file: {:?}",
            seam_file_names(&full)
        );
        let pricing_in_full = full
            .classified
            .iter()
            .filter(|entry| entry.seam.file().ends_with("pricing.rs"))
            .count();
        assert!(pricing_in_full > 0, "fixture must hold changed-file seams");

        assert_eq!(
            seam_file_names(&bound),
            BTreeSet::from(["src/pricing.rs".to_string()])
        );
        assert_eq!(bound_evaluated, pricing_in_full);
        assert_eq!(bound.classified.len(), pricing_in_full);
        assert!(
            full_evaluated > bound_evaluated,
            "old path evaluates callers too"
        );
        assert_eq!(
            bound.unevaluated_seams,
            full.classified.len() - pricing_in_full
        );
        assert_eq!(bound.workspace_cache_key, full.workspace_cache_key);

        // Output identity for the seams that can bind: byte-identical
        // classification and evidence to the unstaged path.
        let render = |entries: Vec<&ClassifiedSeam>| {
            serde_json::to_value(entries).map_err(|error| format!("serialize: {error}"))
        };
        let full_changed = render(
            full.classified
                .iter()
                .filter(|entry| entry.seam.file().ends_with("pricing.rs"))
                .collect(),
        )?;
        let bound_all = render(bound.classified.iter().collect())?;
        assert_eq!(bound_all, full_changed);
        Ok(())
    }

    /// A file holding `functions` predicate seams, every one called by a test
    /// with a different oracle, so the seams do not all share one class.
    fn many_seams_layout(root: &Path, functions: usize) -> Result<(), String> {
        write_file(
            &root.join("Cargo.toml"),
            "[package]\nname = 'one_seam_fixture'\nversion = '0.1.0'\n\n[workspace]\n",
        )?;
        write_file(&root.join("src/lib.rs"), "pub mod limits;\n")?;
        let mut source = String::new();
        let mut tests = String::new();
        for n in 0..functions {
            source.push_str(&format!(
                "pub fn over_{n}(value: i32) -> bool {{\n    value > {n}\n}}\n"
            ));
            let oracle = if n % 2 == 0 {
                format!("assert!(one_seam_fixture::limits::over_{n}({}));", n + 1)
            } else {
                format!("let _ = one_seam_fixture::limits::over_{n}({n});")
            };
            tests.push_str(&format!(
                "#[test]\nfn over_{n}_checks() {{\n    {oracle}\n}}\n"
            ));
        }
        write_file(&root.join("src/limits.rs"), &source)?;
        write_file(&root.join("tests/limits.rs"), &tests)?;
        Ok(())
    }

    /// #13884: a by-id lookup evaluates exactly the selected seam however
    /// many seams the file holds, and that seam's classified entry is
    /// byte-identical to its entry in the whole-file inventory.
    #[test]
    fn one_seam_inventory_evaluates_only_the_selected_seam() -> Result<(), String> {
        for functions in [3usize, 9] {
            let root = make_tempdir(&format!("one-seam-{functions}"))?;
            many_seams_layout(&root, functions)?;
            let config = RiprConfig::default();
            let changed = [PathBuf::from("src/limits.rs")];

            evaluation_probe::reset();
            let full = inventory_diff_scoped_classified_seams_at_with_config(
                &root,
                &config,
                &changed,
                &[],
            )?;
            let full_evaluated = evaluation_probe::evaluated();
            // Fixture premises: at least one seam per function, all evaluated by
            // the whole-file path, and more than one class among them.
            let seams = full.classified.len();
            assert!(seams >= functions, "{:?}", class_names(&full));
            assert_eq!(full_evaluated, seams);
            let classes = full
                .classified
                .iter()
                .map(|entry| entry.class.as_str())
                .collect::<BTreeSet<_>>();
            assert!(classes.len() > 1, "fixture classes: {classes:?}");

            for entry in &full.classified {
                let id = entry.seam.id().as_str();
                evaluation_probe::reset();
                let one = inventory_diff_scoped_seam_at_with_config(&root, &config, &changed, id)?;
                assert_eq!(evaluation_probe::evaluated(), 1, "{functions} seams, {id}");
                assert_eq!(one.unevaluated_seams, seams - 1);
                assert!(!one.evidence_incomplete());
                let one_json = serde_json::to_value(&one.classified)
                    .map_err(|error| format!("serialize: {error}"))?;
                let full_json =
                    serde_json::to_value([entry]).map_err(|error| format!("serialize: {error}"))?;
                assert_eq!(one_json, full_json, "{functions} seams, {id}");
            }

            // Negative control: an id the file does not hold evaluates nothing
            // and yields no entry, as the whole-file lookup would.
            evaluation_probe::reset();
            let missing = inventory_diff_scoped_seam_at_with_config(
                &root,
                &config,
                &changed,
                "seam-id-not-in-file",
            )?;
            assert_eq!(evaluation_probe::evaluated(), 0);
            assert!(missing.classified.is_empty());
            let _ = std::fs::remove_dir_all(&root);
        }
        Ok(())
    }

    fn class_names(inventory: &ScopedClassifiedSeamInventory) -> Vec<(String, &'static str)> {
        inventory
            .classified
            .iter()
            .map(|entry| (entry.seam.id().as_str().to_string(), entry.class.as_str()))
            .collect()
    }

    /// #9210: an unchanged refresh reuses the classified result; any change
    /// to the workspace corpus, the changed-file set or the owner set misses.
    #[test]
    fn bound_seams_inventory_reuse_is_keyed_by_workspace_and_scope() -> Result<(), String> {
        let _seam_limit_mutators = hold_seam_limit_mutators();
        let root = make_tempdir("bound-seams-reuse")?;
        bound_seams_layout(&root)?;
        let config = RiprConfig::default();
        let changed = [PathBuf::from("src/pricing.rs")];
        let owners = ["discounted_total".to_string()];
        let run = |changed: &[PathBuf],
                   owners: &[String]|
         -> Result<(usize, serde_json::Value), String> {
            evaluation_probe::reset();
            let inventory =
                inventory_diff_scoped_bound_seams_at_with_config(&root, &config, changed, owners)?;
            let value = serde_json::to_value(&inventory.classified)
                .map_err(|error| format!("serialize: {error}"))?;
            Ok((evaluation_probe::evaluated(), value))
        };

        let (first_evaluated, first) = run(&changed, &owners)?;
        assert!(first_evaluated > 0, "cold run must evaluate");
        let (second_evaluated, second) = run(&changed, &owners)?;
        assert_eq!(second_evaluated, 0, "unchanged refresh must reuse");
        assert_eq!(second, first, "reuse must not change output");

        // A different changed-file scope never serves the earlier result.
        let (other_scope_evaluated, other_scope) = run(&[PathBuf::from("src/unrelated.rs")], &[])?;
        assert!(other_scope_evaluated > 0);
        assert_ne!(other_scope, first);

        // A production edit changes the corpus key: re-evaluated, fresh.
        write_file(
            &root.join("src/pricing.rs"),
            "pub fn discounted_total(amount: i32, threshold: i32) -> i32 {\n    if amount > threshold { amount - 10 } else { amount }\n}\n",
        )?;
        let (edited_evaluated, edited) = run(&changed, &owners)?;
        assert!(edited_evaluated > 0, "edited workspace must not reuse");
        assert_ne!(edited, first, "edited source must show in the result");

        // A test-only edit changes grip evidence and must also miss.
        let (_, before_test_edit) = run(&changed, &owners)?;
        write_file(
            &root.join("tests/pricing.rs"),
            "#[test]\nfn unrelated_now() {\n    assert!(true);\n}\n",
        )?;
        let (test_edit_evaluated, after_test_edit) = run(&changed, &owners)?;
        let _ = std::fs::remove_dir_all(&root);
        assert!(test_edit_evaluated > 0, "test edit must not reuse");
        assert_ne!(after_test_edit, before_test_edit);
        Ok(())
    }

    /// #9210 with #9108: a warm reuse hit carries the same repo-wide seam-limit
    /// fact as the cold run that stored it, so a refresh never sees an
    /// inventory without its completeness fact.
    #[test]
    fn bound_seams_inventory_reuse_keeps_the_repo_seam_limit_fact() -> Result<(), String> {
        let _seam_limit_mutators = hold_seam_limit_mutators();
        let root = make_tempdir("bound-seams-limit-fact")?;
        bound_seams_layout(&root)?;
        let config = RiprConfig::default();
        let changed = [PathBuf::from("src/pricing.rs")];
        let owners = ["discounted_total".to_string()];

        evaluation_probe::reset();
        let cold =
            inventory_diff_scoped_bound_seams_at_with_config(&root, &config, &changed, &owners)?;
        assert!(evaluation_probe::evaluated() > 0, "cold run must evaluate");
        evaluation_probe::reset();
        let warm =
            inventory_diff_scoped_bound_seams_at_with_config(&root, &config, &changed, &owners)?;
        let reused = evaluation_probe::evaluated() == 0;
        let _ = std::fs::remove_dir_all(&root);

        assert!(reused, "unchanged refresh must reuse");
        assert!(
            cold.repo_seam_limit.is_some(),
            "the bound path must derive the seam-limit fact"
        );
        assert_eq!(
            format!("{:?}", warm.repo_seam_limit),
            format!("{:?}", cold.repo_seam_limit),
            "a reuse hit must keep the cold run's seam-limit fact"
        );
        Ok(())
    }

    /// A comparable projection of everything a consumer reads from a scoped
    /// inventory, excluding the per-run file-fact statistics.
    fn scoped_projection(inventory: &ScopedClassifiedSeamInventory) -> Result<String, String> {
        let classified = serde_json::to_string(&inventory.classified)
            .map_err(|error| format!("serialize: {error}"))?;
        Ok(format!(
            "{classified}|{}|{}|{}|{:?}|{:?}|{:?}|{:?}|{}|{:?}|{:?}",
            inventory.classified_seams_considered,
            inventory.total_rust_files,
            inventory.total_production_files,
            inventory.scoped_production_files,
            inventory.changed_production_files,
            inventory.parser_declined_files,
            inventory.immediate_caller_files,
            inventory.unevaluated_seams,
            inventory.repo_seam_limit,
            inventory.absent_changed_files,
        ))
    }

    fn persisted_entries(root: &Path) -> Vec<PathBuf> {
        let dir = root
            .join("target/ripr/cache/repo-scoped-classified-seams")
            .join(crate::analysis::seam_cache::SCOPED_INVENTORY_CACHE_SCHEMA_VERSION);
        std::fs::read_dir(dir)
            .map(|entries| entries.filter_map(|e| e.ok().map(|e| e.path())).collect())
            .unwrap_or_default()
    }

    /// #9899: a new process (no in-memory reuse) on an unchanged workspace
    /// reads the classified result from disk instead of re-evaluating the
    /// bindable seams, and the result is identical to the computed one.
    #[test]
    fn bound_seams_inventory_persisted_reuse_crosses_processes_with_equal_output()
    -> Result<(), String> {
        let _seam_limit_mutators = hold_seam_limit_mutators();
        let root = make_tempdir("bound-seams-persisted")?;
        bound_seams_layout(&root)?;
        let config = RiprConfig::default();
        let changed = [PathBuf::from("src/pricing.rs")];
        let owners = ["discounted_total".to_string()];
        let identity = {
            let keys = changed
                .iter()
                .map(|path| inventory_scope_key(path))
                .collect::<BTreeSet<_>>();
            let names = owners.iter().map(String::as_str).collect::<BTreeSet<_>>();
            bound_seams_reuse_identity(&keys, &names)
        };

        evaluation_probe::reset();
        let cold =
            inventory_diff_scoped_bound_seams_at_with_config(&root, &config, &changed, &owners)?;
        let cold_evaluated = evaluation_probe::evaluated();
        assert!(cold_evaluated > 0, "cold run must evaluate");
        assert!(!cold.classified.is_empty(), "fixture must classify seams");
        assert_eq!(persisted_entries(&root).len(), 1, "cold run must persist");

        // New process: the in-memory store is empty, the disk entry remains.
        bound_inventory_reuse::forget(&cold.workspace_cache_key, &identity);
        evaluation_probe::reset();
        let warm =
            inventory_diff_scoped_bound_seams_at_with_config(&root, &config, &changed, &owners)?;
        assert_eq!(
            evaluation_probe::evaluated(),
            0,
            "a persisted hit must not re-evaluate any seam"
        );
        assert_eq!(scoped_projection(&warm)?, scoped_projection(&cold)?);
        assert_eq!(warm.workspace_cache_key, cold.workspace_cache_key);

        // The disk hit repopulated the in-process store.
        std::fs::remove_dir_all(root.join("target/ripr/cache/repo-scoped-classified-seams"))
            .map_err(|error| format!("remove persisted layer: {error}"))?;
        evaluation_probe::reset();
        let again =
            inventory_diff_scoped_bound_seams_at_with_config(&root, &config, &changed, &owners)?;
        let reused_in_process = evaluation_probe::evaluated() == 0;
        let _ = std::fs::remove_dir_all(&root);
        assert!(reused_in_process, "a disk hit must also seed the process");
        assert_eq!(scoped_projection(&again)?, scoped_projection(&cold)?);
        Ok(())
    }

    /// #13340: a full classified walk whose evidence warm panicked reports
    /// exactly one pass-wide limitation on its report; the unarmed control and
    /// its cached replay report none.
    #[test]
    fn given_failed_evidence_warm_when_report_runs_then_the_limitation_reaches_it()
    -> Result<(), String> {
        let root = make_tempdir("failed-warm-report-limitation")?;
        write_file(
            &root.join("src/foo.rs"),
            "pub fn discount(amount: i32, threshold: i32) -> bool { amount >= threshold }\n",
        )?;
        let config = RiprConfig::default();
        let failed = {
            let _armed = test_grip_evidence::WarmPanicGuard::arm(1);
            inventory_classified_seams_report_at_with_config(&root, &config)?
        };
        let failed_seams = failed.classified.len();
        assert!(failed_seams > 0, "fixture must classify seams");
        assert!(
            failed
                .classified
                .iter()
                .all(|entry| { test_grip_evidence::is_incomplete_stand_in(&entry.evidence) })
        );
        assert_pass_wide_limitation(&failed.evidence_limitations, failed_seams);

        // Control: unarmed, the same workspace carries none, cold and replayed.
        let healthy = inventory_classified_seams_report_at_with_config(&root, &config)?;
        let replayed = inventory_classified_seams_report_at_with_config(&root, &config)?;
        let _ = std::fs::remove_dir_all(&root);
        assert!(healthy.evidence_limitations.is_empty());
        assert!(replayed.evidence_limitations.is_empty());
        assert!(
            healthy
                .classified
                .iter()
                .all(|entry| { !test_grip_evidence::is_incomplete_stand_in(&entry.evidence) })
        );
        Ok(())
    }

    /// #13340: the lossy tuple wrapper refuses a failed walk with an error
    /// naming `producer_failure` and the pass-wide scope, while the report
    /// variant still returns the one limitation and the unarmed control returns
    /// a complete inventory. Both warm-panic points fail the same way.
    #[test]
    fn given_failed_evidence_warm_when_tuple_wrapper_runs_then_it_refuses() -> Result<(), String> {
        let source =
            "pub fn discount(amount: i32, threshold: i32) -> bool { amount >= threshold }\n";
        let config = RiprConfig::default();

        // Control first, on its own root so its cached healthy walk cannot
        // answer the armed runs: unarmed, the wrapper returns a complete inventory.
        let control_root = make_tempdir("failed-warm-tuple-control")?;
        write_file(&control_root.join("src/foo.rs"), source)?;
        let (healthy, _) = inventory_classified_seams_at_with_config(&control_root, &config)?;
        assert!(!healthy.is_empty(), "fixture must classify seams");
        assert!(
            healthy
                .iter()
                .all(|entry| { !test_grip_evidence::is_incomplete_stand_in(&entry.evidence) })
        );
        let control_report =
            inventory_classified_seams_report_at_with_config(&control_root, &config)?;
        assert!(control_report.evidence_limitations.is_empty());
        control_report.require_complete_evidence("probe")?;
        let _ = std::fs::remove_dir_all(&control_root);

        let root = make_tempdir("failed-warm-tuple-wrapper")?;
        write_file(&root.join("src/foo.rs"), source)?;

        for point in [1u8, 2u8] {
            let failed = {
                let _armed = test_grip_evidence::WarmPanicGuard::arm(point);
                inventory_classified_seams_at_with_config(&root, &config)
            };
            let Err(message) = failed else {
                return Err(format!("point {point}: a failed walk must refuse"));
            };
            assert!(message.contains("producer_failure"), "{message}");
            assert!(message.contains("pass-wide"), "{message}");
            assert!(message.contains("no single file is the cause"), "{message}");

            let report = {
                let _armed = test_grip_evidence::WarmPanicGuard::arm(point);
                inventory_classified_seams_report_at_with_config(&root, &config)?
            };
            assert_pass_wide_limitation(&report.evidence_limitations, report.classified.len());
            let Err(report_message) = report.require_complete_evidence("probe") else {
                return Err(format!("point {point}: the report check must refuse"));
            };
            assert!(
                report_message.starts_with("probe refused"),
                "{report_message}"
            );
            assert!(
                report_message.contains("producer_failure"),
                "{report_message}"
            );
        }
        let _ = std::fs::remove_dir_all(&root);
        Ok(())
    }

    /// #13340: the streamed review walk also carries the pass-wide limitation
    /// when its evidence warm panicked, and none when unarmed.
    #[test]
    fn given_failed_evidence_warm_when_streamed_walk_runs_then_the_limitation_reaches_it()
    -> Result<(), String> {
        struct Observing {
            observed: usize,
            stand_ins: usize,
        }
        impl ScopedEvidenceConsumer for Observing {
            fn in_first_stage(&self, _seam: &RepoSeam) -> bool {
                true
            }
            fn observe(&mut self, _ordinal: usize, entry: ClassifiedSeam) -> Result<(), String> {
                self.observed += 1;
                self.stand_ins +=
                    usize::from(test_grip_evidence::is_incomplete_stand_in(&entry.evidence));
                Ok(())
            }
            fn first_stage_sufficient(&self) -> bool {
                false
            }
            fn retained_payloads(&self) -> usize {
                0
            }
        }
        let root = make_tempdir("failed-warm-streamed-limitation")?;
        bound_seams_layout(&root)?;
        let config = RiprConfig::default();
        let changed = [PathBuf::from("src/pricing.rs")];
        let owners = ["discounted_total".to_string()];
        let mut failed_consumer = Observing {
            observed: 0,
            stand_ins: 0,
        };
        let failed = {
            let _armed = test_grip_evidence::WarmPanicGuard::arm(1);
            inventory_diff_scoped_streamed_seams_at_with_config(
                &root,
                &config,
                &changed,
                &owners,
                &mut failed_consumer,
            )?
        };
        assert!(failed_consumer.observed > 0, "fixture must stream seams");
        assert_eq!(failed_consumer.stand_ins, failed_consumer.observed);
        assert!(failed.evidence_incomplete());
        assert_pass_wide_limitation(&failed.evidence_limitations, failed_consumer.observed);

        let mut healthy_consumer = Observing {
            observed: 0,
            stand_ins: 0,
        };
        let healthy = inventory_diff_scoped_streamed_seams_at_with_config(
            &root,
            &config,
            &changed,
            &owners,
            &mut healthy_consumer,
        )?;
        let _ = std::fs::remove_dir_all(&root);
        assert_eq!(healthy_consumer.observed, failed_consumer.observed);
        assert_eq!(healthy_consumer.stand_ins, 0);
        assert!(!healthy.evidence_incomplete());
        assert!(healthy.evidence_limitations.is_empty());
        Ok(())
    }

    /// #13340: the streamed walk's first-stage-sufficient exit also carries the
    /// pass-wide limitation, and none when unarmed.
    #[test]
    fn given_failed_evidence_warm_when_streamed_first_stage_suffices_then_the_limitation_reaches_it()
    -> Result<(), String> {
        struct Sufficient {
            observed: usize,
            stand_ins: usize,
        }
        impl ScopedEvidenceConsumer for Sufficient {
            fn in_first_stage(&self, _seam: &RepoSeam) -> bool {
                true
            }
            fn observe(&mut self, _ordinal: usize, entry: ClassifiedSeam) -> Result<(), String> {
                self.observed += 1;
                self.stand_ins +=
                    usize::from(test_grip_evidence::is_incomplete_stand_in(&entry.evidence));
                Ok(())
            }
            fn first_stage_sufficient(&self) -> bool {
                true
            }
            fn retained_payloads(&self) -> usize {
                0
            }
        }
        let path = PathBuf::from("src/lib.rs");
        let index = index_from_files(&[(
            path.clone(),
            "pub fn eligible(n:i32)->bool { n >= 10 }\npub fn other(n:i32)->bool { n < 20 }",
        )])?;
        let seams = inventory_seams_from_index(&[path], &index);
        assert!(seams.len() >= 2, "fixture must produce several seams");
        let mut failed = Sufficient {
            observed: 0,
            stand_ins: 0,
        };
        let (evaluated, skipped, limitations) = {
            let _armed = test_grip_evidence::WarmPanicGuard::arm(1);
            classify_scoped_seams_streamed(&seams, &index, &mut failed, 1)?
        };
        assert_eq!((evaluated, skipped), (seams.len(), 0));
        assert_eq!(failed.observed, seams.len());
        assert_eq!(failed.stand_ins, failed.observed);
        assert_pass_wide_limitation(&limitations, seams.len());

        let mut healthy = Sufficient {
            observed: 0,
            stand_ins: 0,
        };
        let (_, _, control) = classify_scoped_seams_streamed(&seams, &index, &mut healthy, 1)?;
        assert_eq!(healthy.observed, seams.len());
        assert_eq!(healthy.stand_ins, 0);
        assert!(control.is_empty());
        Ok(())
    }

    /// #13340: the non-streamed walk's second-stage exit (a declining
    /// `sufficient`) carries the pass-wide limitation, and none when unarmed.
    #[test]
    fn given_failed_evidence_warm_when_staged_scope_declines_first_stage_then_the_limitation_reaches_it()
    -> Result<(), String> {
        let prod = PathBuf::from("src/pricing.rs");
        let prod_source = "pub fn discounted_total(a: i32, t: i32) -> i32 {\n    if a >= t { a - 10 } else { a }\n}\n\npub fn taxed_total(a: i32) -> i32 {\n    if a > 100 { a + 5 } else { a }\n}\n";
        let index = index_from_files(&[(prod.clone(), prod_source)])?;
        let seams = inventory_seams_from_index(&[prod], &index);
        let first = |seam: &RepoSeam| seam.owner().ends_with("discounted_total");
        let first_count = seams.iter().filter(|seam| first(seam)).count();
        assert!(
            first_count > 0 && first_count < seams.len(),
            "fixture must split into both stages"
        );
        let decline = |_: &[ClassifiedSeam]| false;
        let stages = DiffScopeEvidenceStages {
            first: &first,
            sufficient: &decline,
            reuse: None,
        };
        let (failed, skipped, limitations) = {
            let _armed = test_grip_evidence::WarmPanicGuard::arm(1);
            classify_scoped_seams(seams.clone(), &index, Some(&stages))?
        };
        assert_eq!((failed.len(), skipped), (seams.len(), 0));
        assert!(
            failed
                .iter()
                .all(|entry| test_grip_evidence::is_incomplete_stand_in(&entry.evidence))
        );
        assert_pass_wide_limitation(&limitations, seams.len());

        let (healthy, _, control) = classify_scoped_seams(seams, &index, Some(&stages))?;
        assert!(
            healthy
                .iter()
                .all(|entry| !test_grip_evidence::is_incomplete_stand_in(&entry.evidence))
        );
        assert!(control.is_empty());
        Ok(())
    }

    /// #13340: the pilot change classification carries the pass-wide limitation
    /// apart from `absent_file_limitations`, and none when unarmed.
    #[test]
    fn given_failed_evidence_warm_when_change_is_classified_then_the_limitation_reaches_it()
    -> Result<(), String> {
        let root = make_tempdir("failed-warm-change-limitation")?;
        bound_seams_layout(&root)?;
        let config = RiprConfig::default();
        let changed = [PathBuf::from("src/pricing.rs")];
        let classify = || {
            classify_seams_in_files_at_with_config(&root, &config, &changed, &changed, &|_| true)
        };
        let failed = {
            let _armed = test_grip_evidence::WarmPanicGuard::arm(1);
            classify()?
        };
        assert!(!failed.classified.is_empty(), "fixture must classify seams");
        assert_pass_wide_limitation(&failed.evidence_limitations, failed.classified.len());
        assert!(
            failed.absent_file_limitations.is_empty(),
            "the pass failure is not an absent-file limitation"
        );
        let healthy = classify()?;
        let _ = std::fs::remove_dir_all(&root);
        assert!(!healthy.classified.is_empty());
        assert!(healthy.evidence_limitations.is_empty());
        Ok(())
    }

    /// #13340: the callers with no limitation channel fail closed. The unarmed
    /// control classifies real evidence first (so the fixture demonstrably reaches
    /// the walk), then a failed warm is an explicit error, never a complete
    /// result of opaque stand-ins.
    #[test]
    fn given_failed_evidence_warm_when_uncached_walk_runs_then_it_fails_closed()
    -> Result<(), String> {
        let root = make_tempdir("failed-warm-uncached")?;
        bound_seams_layout(&root)?;
        let config = RiprConfig::default();
        let healthy = inventory_classified_seams_uncached_with_config(&root, &config);
        let failed = {
            let _armed = test_grip_evidence::WarmPanicGuard::arm(1);
            inventory_classified_seams_uncached_with_config(&root, &config)
        };
        let _ = std::fs::remove_dir_all(&root);
        let healthy = healthy?;
        assert!(!healthy.is_empty(), "fixture must classify seams");
        assert!(
            healthy
                .iter()
                .all(|entry| !test_grip_evidence::is_incomplete_stand_in(&entry.evidence))
        );
        let Err(message) = failed else {
            return Err("a failed warm must not return a complete uncached walk".into());
        };
        assert!(message.contains("uncached seam walk stopped"), "{message}");
        assert!(message.contains("pass-wide"), "{message}");
        Ok(())
    }

    #[test]
    fn given_failed_evidence_warm_when_targeted_rerun_runs_then_it_fails_closed()
    -> Result<(), String> {
        let root = make_tempdir("failed-warm-targeted")?;
        write_file(
            &root.join("Cargo.toml"),
            "[package]\nname = \"pricing_fixture\"\nversion = \"0.1.0\"\nedition = \"2024\"\n",
        )?;
        write_file(
            &root.join("src/lib.rs"),
            "pub fn discounted_total(amount: i32) -> i32 { if amount >= 100 { amount - 10 } else { amount } }\n",
        )?;
        write_file(
            &root.join("tests/pricing.rs"),
            "use pricing_fixture::discounted_total;\n#[test]\nfn discounted_total_case() {\n    assert_eq!(discounted_total(100), 90);\n}\n",
        )?;
        let config = RiprConfig::default();
        let rerun = || {
            inventory_changed_test_classified_seams_at_with_config_node(
                &root,
                &config,
                Path::new("tests/pricing.rs"),
                None,
            )
        };
        let healthy = rerun();
        let failed = {
            let _armed = test_grip_evidence::WarmPanicGuard::arm(1);
            rerun()
        };
        let _ = std::fs::remove_dir_all(&root);
        let healthy = healthy.map_err(String::from)?;
        assert!(!healthy.classified.is_empty(), "fixture must select seams");
        assert!(
            healthy
                .classified
                .iter()
                .all(|entry| !test_grip_evidence::is_incomplete_stand_in(&entry.evidence))
        );
        match failed {
            Err(TargetedTestInventoryError::Analysis(message)) => {
                assert!(message.contains("targeted test rerun stopped"), "{message}");
            }
            Err(TargetedTestInventoryError::Selector { kind, .. }) => {
                return Err(format!("selector limitation `{kind}` is not the failure"));
            }
            Ok(_) => return Err("a failed warm must not return a complete rerun".into()),
        }
        Ok(())
    }

    #[test]
    fn given_failed_evidence_warm_when_file_is_classified_then_it_fails_closed()
    -> Result<(), String> {
        let root = make_tempdir("failed-warm-in-file")?;
        bound_seams_layout(&root)?;
        let config = RiprConfig::default();
        let lib = PathBuf::from("src/pricing.rs");
        let evidence = vec![PathBuf::from("tests/pricing.rs")];
        let mut shared: Option<FileSeamIndex> = None;
        let healthy = classify_seams_in_file_with_shared_index(
            &root,
            &config,
            &lib,
            &evidence,
            &mut shared,
            None,
        );
        // The shared-index form reuses the index the healthy run stored.
        let failed_shared = {
            let _armed = test_grip_evidence::WarmPanicGuard::arm(1);
            classify_seams_in_file_with_shared_index(
                &root,
                &config,
                &lib,
                &evidence,
                &mut shared,
                None,
            )
        };
        let failed_fresh = {
            let _armed = test_grip_evidence::WarmPanicGuard::arm(1);
            classify_seams_in_file_with_shared_index(
                &root, &config, &lib, &evidence, &mut None, None,
            )
        };
        let _ = std::fs::remove_dir_all(&root);
        let healthy = healthy?;
        assert!(!healthy.is_empty(), "fixture must classify seams");
        assert!(shared.is_some(), "the healthy run must populate the index");
        assert!(
            healthy
                .iter()
                .all(|entry| !test_grip_evidence::is_incomplete_stand_in(&entry.evidence))
        );
        for failed in [failed_shared, failed_fresh] {
            let Err(message) = failed else {
                return Err("a failed warm must not classify the file as complete".into());
            };
            assert!(
                message.contains("in-file seam classification stopped"),
                "{message}"
            );
        }
        Ok(())
    }

    /// The one pass-wide `producer_failure` limitation of a failed evidence
    /// pass (#13340): typed, path-less, and counting every affected seam.
    fn assert_pass_wide_limitation(
        limitations: &[crate::analysis_outcome::AnalysisLimitation],
        seams: usize,
    ) {
        assert_eq!(limitations.len(), 1, "exactly one pass-wide limitation");
        let limitation = &limitations[0];
        assert_eq!(
            limitation.kind,
            crate::analysis_outcome::AnalysisLimitationKind::ProducerFailure
        );
        assert!(limitation.path.is_none(), "no file is named as the cause");
        let detail = limitation.bounded_detail.as_deref().unwrap_or_default();
        assert!(detail.contains("pass-wide"), "{detail}");
        assert!(detail.contains(&format!("{seams} seams in ")), "{detail}");
    }

    /// #13340: a persisted scoped entry written by pre-fix code from a failed
    /// walk is a miss on load; a valid entry still replays.
    #[test]
    fn bound_seams_prefix_stand_in_persisted_entry_is_a_miss() -> Result<(), String> {
        let root = make_tempdir("bound-seams-prefix-stand-in")?;
        bound_seams_layout(&root)?;
        let config = RiprConfig::default();
        let changed = [PathBuf::from("src/pricing.rs")];
        let owners = ["discounted_total".to_string()];
        let identity = {
            let keys = changed
                .iter()
                .map(|path| inventory_scope_key(path))
                .collect::<BTreeSet<_>>();
            let names = owners.iter().map(String::as_str).collect::<BTreeSet<_>>();
            bound_seams_reuse_identity(&keys, &names)
        };
        let mut failed = {
            let _armed = test_grip_evidence::WarmPanicGuard::arm(1);
            inventory_diff_scoped_bound_seams_at_with_config(&root, &config, &changed, &owners)?
        };
        assert!(failed.evidence_incomplete() && !failed.classified.is_empty());
        // Pre-fix code had no flag and stored the result: model that through
        // the real persisted store.
        let cache = crate::analysis::seam_cache::RepoScopedInventoryCache::at(&root);
        failed.evidence_limitations.clear();
        let key = failed.workspace_cache_key.clone();
        persisted_bound_inventory::store(&cache, &key, &identity, &failed);
        assert_eq!(persisted_entries(&root).len(), 1, "stand-in entry written");
        let replayed = persisted_bound_inventory::lookup(&cache, &key, &identity);
        assert!(replayed.is_none(), "stand-in entry must be a miss");

        // The next real run recomputes real evidence and overwrites it.
        evaluation_probe::reset();
        let healthy =
            inventory_diff_scoped_bound_seams_at_with_config(&root, &config, &changed, &owners)?;
        let evaluated = evaluation_probe::evaluated();
        assert!(evaluated > 0, "stand-in entry must not short-circuit");
        assert!(
            healthy
                .classified
                .iter()
                .all(|entry| { !test_grip_evidence::is_incomplete_stand_in(&entry.evidence) })
        );
        // Control: the valid entry now hits.
        let hit = persisted_bound_inventory::lookup(&cache, &key, &identity);
        let _ = std::fs::remove_dir_all(&root);
        assert!(hit.is_some(), "a valid persisted entry still hits");
        Ok(())
    }

    /// #13340: a scoped walk whose evidence warm panicked (#11524) fails every
    /// seam closed, and that transient result is neither persisted nor seeded
    /// into the process, so the next refresh recomputes real evidence.
    #[test]
    fn bound_seams_failed_warm_is_never_stored_or_replayed_as_complete() -> Result<(), String> {
        let root = make_tempdir("bound-seams-failed-warm")?;
        bound_seams_layout(&root)?;
        let config = RiprConfig::default();
        let changed = [PathBuf::from("src/pricing.rs")];
        let owners = ["discounted_total".to_string()];
        let identity = {
            let keys = changed
                .iter()
                .map(|path| inventory_scope_key(path))
                .collect::<BTreeSet<_>>();
            let names = owners.iter().map(String::as_str).collect::<BTreeSet<_>>();
            bound_seams_reuse_identity(&keys, &names)
        };

        let failed = {
            let _armed = test_grip_evidence::WarmPanicGuard::arm(1);
            inventory_diff_scoped_bound_seams_at_with_config(&root, &config, &changed, &owners)?
        };
        let stand_in_count = failed
            .classified
            .iter()
            .filter(|entry| {
                entry.evidence.reach.summary == test_grip_evidence::SEAM_EVIDENCE_INCOMPLETE
            })
            .count();
        let in_process =
            bound_inventory_reuse::lookup(&failed.workspace_cache_key, &identity).is_some();
        let persisted = persisted_entries(&root).len();
        assert!(!failed.classified.is_empty(), "fixture must classify seams");
        assert!(failed.evidence_incomplete());
        assert_pass_wide_limitation(&failed.evidence_limitations, failed.classified.len());
        assert_eq!(stand_in_count, failed.classified.len());
        assert!(!in_process, "a failed walk must not seed the process");
        assert_eq!(persisted, 0, "a failed walk must not persist");

        // Control: unarmed, the same inputs recompute real evidence, report a
        // complete walk and are stored.
        evaluation_probe::reset();
        let healthy =
            inventory_diff_scoped_bound_seams_at_with_config(&root, &config, &changed, &owners)?;
        let evaluated = evaluation_probe::evaluated();
        let persisted_after = persisted_entries(&root).len();
        let _ = std::fs::remove_dir_all(&root);
        assert!(evaluated > 0, "the failed run must not have been replayed");
        assert!(!healthy.evidence_incomplete());
        assert!(healthy.evidence_limitations.is_empty());
        assert!(healthy.classified.iter().all(|entry| {
            entry.evidence.reach.summary != test_grip_evidence::SEAM_EVIDENCE_INCOMPLETE
        }));
        assert_eq!(persisted_after, 1, "a complete walk persists");
        Ok(())
    }

    /// #9899: a source that moves between the hashing read and the persisted
    /// lookup is refused exactly like the computing path, with no in-process
    /// entry to hide behind, and a refused run serves nothing.
    #[test]
    fn bound_seams_persisted_hit_refuses_a_source_moved_after_hashing() -> Result<(), String> {
        let _seam_limit_mutators = hold_seam_limit_mutators();
        let root = make_tempdir("bound-seams-persisted-moved")?;
        bound_seams_layout(&root)?;
        let config = RiprConfig::default();
        let changed = [PathBuf::from("src/pricing.rs")];
        let owners = ["discounted_total".to_string()];
        let identity = {
            let keys = changed
                .iter()
                .map(|path| inventory_scope_key(path))
                .collect::<BTreeSet<_>>();
            let names = owners.iter().map(String::as_str).collect::<BTreeSet<_>>();
            bound_seams_reuse_identity(&keys, &names)
        };
        let cold =
            inventory_diff_scoped_bound_seams_at_with_config(&root, &config, &changed, &owners)?;
        assert_eq!(persisted_entries(&root).len(), 1, "cold run must persist");

        // Stable-input parity: a new process serves the same bytes.
        bound_inventory_reuse::forget(&cold.workspace_cache_key, &identity);
        let stable =
            inventory_diff_scoped_bound_seams_at_with_config(&root, &config, &changed, &owners)?;
        assert_eq!(scoped_projection(&stable)?, scoped_projection(&cold)?);

        // New process again; the source moves right after the hashing read.
        bound_inventory_reuse::forget(&cold.workspace_cache_key, &identity);
        let pricing = root.join("src/pricing.rs");
        let edit = pricing.clone();
        between_passes::install(&root, move || {
            let _ = std::fs::write(
                &edit,
                "pub fn discounted_total(amount: i32, threshold: i32) -> i32 {\n    if amount > threshold { amount - 10 } else { amount }\n}\n",
            );
        });
        evaluation_probe::reset();
        let refused =
            inventory_diff_scoped_bound_seams_at_with_config(&root, &config, &changed, &owners);
        let evaluated = evaluation_probe::evaluated();
        let seeded = bound_inventory_reuse::lookup(&cold.workspace_cache_key, &identity).is_some();
        let _ = std::fs::remove_dir_all(&root);
        match refused {
            Err(message) if message.contains("changed during analysis") => {}
            other => return Err(format!("a moved source must be refused, got {other:?}")),
        }
        assert_eq!(evaluated, 0, "the refusal must not classify anything");
        assert!(!seeded, "a refused hit must not seed the process store");
        Ok(())
    }

    /// #9899: the process-local hit makes the same corpus check as the
    /// persisted one: a same-length edit with the mtime restored, landing
    /// after the lookup hit, is refused rather than returning the old result.
    #[test]
    fn bound_seams_reuse_refuses_moved_content_before_return_or_seed() -> Result<(), String> {
        let _seam_limit_mutators = hold_seam_limit_mutators();
        let root = make_tempdir("bound-seams-memory-moved")?;
        bound_seams_layout(&root)?;
        let config = RiprConfig::default();
        let changed = [PathBuf::from("src/pricing.rs")];
        let owners = ["discounted_total".to_string()];
        let pricing = root.join("src/pricing.rs");
        inventory_diff_scoped_bound_seams_at_with_config(&root, &config, &changed, &owners)?;

        let modified = std::fs::metadata(&pricing)
            .and_then(|metadata| metadata.modified())
            .map_err(|error| format!("stat: {error}"))?;
        let original = std::fs::read_to_string(&pricing).map_err(|error| error.to_string())?;
        let edited = original.replace(">=", "> ");
        assert_eq!(edited.len(), original.len(), "the edit keeps the length");
        let edit_path = pricing.clone();
        bound_inventory_reuse::on_next_hit(Box::new(move || {
            let _ = std::fs::write(&edit_path, &edited);
            let _ = std::fs::File::options()
                .write(true)
                .open(&edit_path)
                .and_then(|file| file.set_modified(modified));
        }));
        let refused =
            inventory_diff_scoped_bound_seams_at_with_config(&root, &config, &changed, &owners);
        let _ = std::fs::remove_dir_all(&root);
        match refused {
            Err(message) if message.contains("changed during analysis") => Ok(()),
            other => Err(format!("a moved source must be refused, got {other:?}")),
        }
    }

    /// #9899: a same-length source edit with the modification time restored
    /// still misses the persisted entry, because the key is content-based.
    #[test]
    fn bound_seams_persisted_entry_misses_a_same_length_edit_with_restored_mtime()
    -> Result<(), String> {
        let _seam_limit_mutators = hold_seam_limit_mutators();
        let root = make_tempdir("bound-seams-persisted-mtime")?;
        bound_seams_layout(&root)?;
        let config = RiprConfig::default();
        let changed = [PathBuf::from("src/pricing.rs")];
        let owners = ["discounted_total".to_string()];
        let pricing = root.join("src/pricing.rs");
        let cold =
            inventory_diff_scoped_bound_seams_at_with_config(&root, &config, &changed, &owners)?;
        let identity = {
            let keys = changed
                .iter()
                .map(|path| inventory_scope_key(path))
                .collect::<BTreeSet<_>>();
            let names = owners.iter().map(String::as_str).collect::<BTreeSet<_>>();
            bound_seams_reuse_identity(&keys, &names)
        };
        bound_inventory_reuse::forget(&cold.workspace_cache_key, &identity);

        let modified = std::fs::metadata(&pricing)
            .and_then(|metadata| metadata.modified())
            .map_err(|error| format!("stat: {error}"))?;
        let original = std::fs::read_to_string(&pricing).map_err(|error| error.to_string())?;
        let edited = original.replace(">=", "> ");
        assert_eq!(edited.len(), original.len(), "the edit keeps the length");
        write_file(&pricing, &edited)?;
        std::fs::File::options()
            .write(true)
            .open(&pricing)
            .and_then(|file| file.set_modified(modified))
            .map_err(|error| format!("restore mtime: {error}"))?;

        evaluation_probe::reset();
        let warm =
            inventory_diff_scoped_bound_seams_at_with_config(&root, &config, &changed, &owners)?;
        let evaluated = evaluation_probe::evaluated();
        let _ = std::fs::remove_dir_all(&root);
        assert!(evaluated > 0, "a content change must recompute");
        assert_ne!(scoped_projection(&warm)?, scoped_projection(&cold)?);
        Ok(())
    }

    /// #7357: the inventory's consumed-source carrier is this invocation's own
    /// observation of the raw corpus bytes on every path: computed, served from
    /// the process-wide result, and served from the persisted result. A reused
    /// result never replays an earlier carrier, and an edit changes it.
    #[test]
    fn bound_seams_inventory_attaches_this_invocations_consumed_bytes_on_every_path()
    -> Result<(), String> {
        let _seam_limit_mutators = hold_seam_limit_mutators();
        use crate::analysis::consumed_source::ConsumedRustSources;
        let root = make_tempdir("bound-seams-consumed-carrier")?;
        bound_seams_layout(&root)?;
        let config = RiprConfig::default();
        let changed = [PathBuf::from("src/pricing.rs")];
        let owners = ["discounted_total".to_string()];
        let corpus = crate::analysis::workspace::discover_rust_files(&root)?;
        assert!(!corpus.is_empty(), "the fixture must hold a Rust corpus");
        let expected = |root: &Path| -> Result<ConsumedRustSources, String> {
            let mut expected = ConsumedRustSources::default();
            for path in &corpus {
                let bytes = std::fs::read(root.join(path)).map_err(|error| error.to_string())?;
                expected.record(path, Some(&bytes));
            }
            Ok(expected)
        };
        let assert_observes = |inventory: &ScopedClassifiedSeamInventory,
                               root: &Path,
                               path: &str|
         -> Result<(), String> {
            let expected = expected(root)?;
            for file in &corpus {
                if inventory.consumed_sources.digest(file) != expected.digest(file) {
                    return Err(format!(
                        "{path}: carrier lost or misattributed the bytes of {}",
                        file.display()
                    ));
                }
                if expected.digest(file).is_none() {
                    return Err(format!("{path}: expected carrier is empty"));
                }
            }
            Ok(())
        };
        let identity = {
            let keys = changed
                .iter()
                .map(|path| inventory_scope_key(path))
                .collect::<BTreeSet<_>>();
            let names = owners.iter().map(String::as_str).collect::<BTreeSet<_>>();
            bound_seams_reuse_identity(&keys, &names)
        };

        evaluation_probe::reset();
        let cold =
            inventory_diff_scoped_bound_seams_at_with_config(&root, &config, &changed, &owners)?;
        assert!(evaluation_probe::evaluated() > 0, "the cold run computes");
        assert_observes(&cold, &root, "computed")?;

        evaluation_probe::reset();
        let memory =
            inventory_diff_scoped_bound_seams_at_with_config(&root, &config, &changed, &owners)?;
        assert_eq!(evaluation_probe::evaluated(), 0, "the warm run is a reuse");
        assert_observes(&memory, &root, "process-wide reuse")?;

        bound_inventory_reuse::forget(&cold.workspace_cache_key, &identity);
        evaluation_probe::reset();
        let persisted =
            inventory_diff_scoped_bound_seams_at_with_config(&root, &config, &changed, &owners)?;
        assert_eq!(
            evaluation_probe::evaluated(),
            0,
            "the persisted run is a reuse"
        );
        assert_observes(&persisted, &root, "persisted reuse")?;

        // An edit to a consumed file the changed scope does not name changes
        // the corpus: the carrier follows the new bytes, not the cached ones.
        let helper = root.join("src/unrelated.rs");
        write_file(&helper, "pub fn unrelated_value() -> i32 {\n    41\n}\n")?;
        let edited =
            inventory_diff_scoped_bound_seams_at_with_config(&root, &config, &changed, &owners)?;
        let after_edit = expected(&root)?;
        let _ = std::fs::remove_dir_all(&root);
        assert_eq!(
            edited
                .consumed_sources
                .digest(Path::new("src/unrelated.rs")),
            after_edit.digest(Path::new("src/unrelated.rs")),
        );
        assert_ne!(
            edited
                .consumed_sources
                .digest(Path::new("src/unrelated.rs")),
            cold.consumed_sources.digest(Path::new("src/unrelated.rs")),
            "the carrier must not replay the earlier observation"
        );
        Ok(())
    }

    /// #9899: a persisted entry is served only for the exact workspace and
    /// scope. An edit, another scope, a damaged entry or a tampered payload
    /// each recompute and produce what an uncached run produces.
    #[test]
    fn bound_seams_inventory_persisted_entry_never_serves_a_different_state() -> Result<(), String>
    {
        let _seam_limit_mutators = hold_seam_limit_mutators();
        let root = make_tempdir("bound-seams-persisted-miss")?;
        bound_seams_layout(&root)?;
        let config = RiprConfig::default();
        let changed = [PathBuf::from("src/pricing.rs")];
        let owners = ["discounted_total".to_string()];
        let forget = |inventory: &ScopedClassifiedSeamInventory, changed: &[PathBuf]| {
            let keys = changed
                .iter()
                .map(|path| inventory_scope_key(path))
                .collect::<BTreeSet<_>>();
            let names = owners.iter().map(String::as_str).collect::<BTreeSet<_>>();
            bound_inventory_reuse::forget(
                &inventory.workspace_cache_key,
                &bound_seams_reuse_identity(&keys, &names),
            );
        };
        let run = |changed: &[PathBuf]| -> Result<(usize, ScopedClassifiedSeamInventory), String> {
            evaluation_probe::reset();
            let inventory =
                inventory_diff_scoped_bound_seams_at_with_config(&root, &config, changed, &owners)?;
            Ok((evaluation_probe::evaluated(), inventory))
        };

        let (_, cold) = run(&changed)?;
        let baseline = scoped_projection(&cold)?;
        forget(&cold, &changed);
        let pricing_entry = persisted_entries(&root)
            .pop()
            .ok_or("the cold run must persist an entry")?;

        // Another changed-file scope misses the entry stored for this one.
        let other = [PathBuf::from("src/unrelated.rs")];
        let (other_evaluated, other_inventory) = run(&other)?;
        assert!(other_evaluated > 0, "a different scope must recompute");
        assert_ne!(scoped_projection(&other_inventory)?, baseline);
        forget(&other_inventory, &other);

        // A damaged entry is ignored and recomputed to the same result.
        let entry = pricing_entry;
        let original = std::fs::read(&entry).map_err(|error| format!("read entry: {error}"))?;
        std::fs::write(&entry, b"{ not json").map_err(|error| format!("damage: {error}"))?;
        let (damaged_evaluated, damaged) = run(&changed)?;
        assert!(damaged_evaluated > 0, "a damaged entry must recompute");
        assert_eq!(scoped_projection(&damaged)?, baseline);
        forget(&damaged, &changed);

        // A payload edited without its digest is refused, never served.
        let text = String::from_utf8(original).map_err(|error| format!("utf8: {error}"))?;
        let tampered = text.replacen(
            &format!("\"total_rust_files\":{}", cold.total_rust_files),
            &format!("\"total_rust_files\":{}", cold.total_rust_files + 7),
            1,
        );
        assert_ne!(tampered, text, "the tamper must change the payload");
        std::fs::write(&entry, tampered).map_err(|error| format!("tamper: {error}"))?;
        let (tampered_evaluated, tampered_inventory) = run(&changed)?;
        assert!(tampered_evaluated > 0, "a tampered entry must recompute");
        assert_eq!(scoped_projection(&tampered_inventory)?, baseline);
        forget(&tampered_inventory, &changed);

        // A production edit changes the workspace key: recompute, fresh result.
        write_file(
            &root.join("src/pricing.rs"),
            "pub fn discounted_total(amount: i32, threshold: i32) -> i32 {\n    if amount > threshold { amount - 10 } else { amount }\n}\n",
        )?;
        let (edited_evaluated, edited) = run(&changed)?;
        let _ = std::fs::remove_dir_all(&root);
        assert!(edited_evaluated > 0, "an edited workspace must recompute");
        assert_ne!(scoped_projection(&edited)?, baseline);
        Ok(())
    }

    #[test]
    fn bound_seams_inventory_reuse_hit_honors_cancellation() -> Result<(), String> {
        let _seam_limit_mutators = hold_seam_limit_mutators();
        let root = make_tempdir("bound-seams-hit-cancel")?;
        bound_seams_layout(&root)?;
        let config = RiprConfig::default();
        let changed = [PathBuf::from("src/pricing.rs")];
        let owners = ["discounted_total".to_string()];
        inventory_diff_scoped_bound_seams_at_with_config(&root, &config, &changed, &owners)?;

        let token = cancellation::AnalysisCancellationToken::new();
        let fired = std::rc::Rc::new(std::cell::Cell::new(false));
        let cancel_token = token.clone();
        let hook_fired = std::rc::Rc::clone(&fired);
        // Cancel only once the lookup has hit, after the entry checkpoint and
        // workspace collection, so only the hit's own checkpoint can notice.
        bound_inventory_reuse::on_next_hit(Box::new(move || {
            hook_fired.set(true);
            cancel_token.cancel(cancellation::AnalysisAbortKind::Cancelled);
        }));
        let result = cancellation::with_token(&token, || {
            inventory_diff_scoped_bound_seams_at_with_config(&root, &config, &changed, &owners)
        });
        let _ = std::fs::remove_dir_all(&root);

        assert!(fired.get(), "the second call must reach a reuse hit");
        assert_eq!(
            result.err().as_deref(),
            Some("analysis cancelled: Cancelled"),
            "a run cancelled during a reuse hit must not commit the reused inventory"
        );
        Ok(())
    }

    #[test]
    fn scoped_sets_strip_repeated_dot_slash_prefixes() -> Result<(), String> {
        // Parity with `trim_start_matches`: a `././`-prefixed change scopes
        // exactly like its bare counterpart (#6887 review). Portable: the
        // rule holds on every host.
        let root = make_tempdir("repeated-prefix-scope")?;
        no_impact_layout(&root)?;
        write_file(&root.join("src/first.rs"), "pub fn a() -> i32 { 1 }\n")?;
        let config = RiprConfig::default();
        let inventory = inventory_diff_scoped_classified_seams_at_with_config(
            &root,
            &config,
            &[PathBuf::from("././src/first.rs")],
            &[],
        )?;
        let _ = std::fs::remove_dir_all(&root);
        let names: Vec<_> = inventory
            .changed_production_files
            .iter()
            .filter_map(|path| path.file_name().map(|name| name.to_string_lossy()))
            .collect();
        if names != ["first.rs"] {
            return Err(format!("repeated prefix must scope the file: {names:?}"));
        }
        Ok(())
    }

    /// Two files differing only in invalid UTF-8 bytes must not merge in
    /// scope: scoping one leaves its sibling out (#6884). Unix-only:
    /// only Unix admits invalid-byte file names.
    // APFS and HFS+ refuse a file name that is not valid UTF-8 (EILSEQ,
    // #16104), so the stimulus cannot exist on an Apple host.
    #[cfg(all(unix, not(target_vendor = "apple")))]
    #[test]
    fn scoped_sets_keep_invalid_byte_names_distinct() -> Result<(), String> {
        use std::ffi::{OsStr, OsString};
        use std::os::unix::ffi::{OsStrExt, OsStringExt};

        let root = make_tempdir("invalid-byte-scope")?;
        no_impact_layout(&root)?;
        let first = PathBuf::from(OsString::from_vec(b"src/pricing_\xff.rs".to_vec()));
        let second = PathBuf::from(OsString::from_vec(b"src/pricing_\xfe.rs".to_vec()));
        write_file(&root.join(&first), "pub fn a() -> i32 { 1 }\n")?;
        write_file(&root.join(&second), "pub fn b() -> i32 { 2 }\n")?;
        let config = RiprConfig::default();
        let inventory = inventory_diff_scoped_classified_seams_at_with_config(
            &root,
            &config,
            std::slice::from_ref(&first),
            &[],
        )?;
        let _ = std::fs::remove_dir_all(&root);
        let names: Vec<&OsStr> = inventory
            .changed_production_files
            .iter()
            .filter_map(|path| path.file_name())
            .collect();
        // Exact `OsStr` comparison: a lossy rendering would merge the
        // witnesses the same way the bug does.
        if names != [OsStr::from_bytes(b"pricing_\xff.rs")] {
            return Err(format!(
                "scope must hold exactly the changed invalid-byte file: {names:?}"
            ));
        }
        Ok(())
    }

    #[test]
    fn scope_key_matches_the_lossy_normalizations() {
        // Same slash and `./` rules as the lossy rendering, on every host;
        // distinct spellings stay distinct. Property-shaped because the key
        // encoding itself is platform-native (bytes vs wide units).
        assert_eq!(
            inventory_scope_key(Path::new(r"src\lib.rs")),
            inventory_scope_key(Path::new("src/lib.rs"))
        );
        assert_eq!(
            inventory_scope_key(Path::new("./src/lib.rs")),
            inventory_scope_key(Path::new("src/lib.rs"))
        );
        // Repeated prefixes strip entirely, like `trim_start_matches`.
        assert_eq!(
            inventory_scope_key(Path::new("././src/lib.rs")),
            inventory_scope_key(Path::new("src/lib.rs"))
        );
        assert_ne!(
            inventory_scope_key(Path::new("src/a.rs")),
            inventory_scope_key(Path::new("src/b.rs"))
        );
    }

    /// Lone surrogates stay distinct in scope keys. Non-Unix-only: only
    /// there do paths admit them.
    #[cfg(not(unix))]
    #[test]
    fn scope_key_keeps_lone_surrogates_distinct() {
        use std::ffi::OsString;
        use std::os::windows::ffi::OsStringExt;

        let first = PathBuf::from(OsString::from_wide(&[
            0x0073, 0xD800, 0x002E, 0x0072, 0x0073,
        ]));
        let second = PathBuf::from(OsString::from_wide(&[
            0x0073, 0xD801, 0x002E, 0x0072, 0x0073,
        ]));
        assert_ne!(inventory_scope_key(&first), inventory_scope_key(&second));
        assert_ne!(
            inventory_scope_key(&first),
            inventory_scope_key(Path::new("s.rs"))
        );
        // The old lossy key merges these witnesses; the scope key must not.
        assert_eq!(
            normalized_inventory_path(&first),
            normalized_inventory_path(&second)
        );
    }

    #[test]
    fn given_content_change_with_mtime_bump_when_inventory_reruns_then_recomputes_and_refreshes_mapping()
    -> Result<(), String> {
        let _seam_limit_mutators = hold_seam_limit_mutators();
        // A content change that also bumps the mtime must invalidate the
        // fingerprint mapping: the rerun recomputes (the doctored cache
        // entry under the old key is NOT served) and stores a fresh
        // fingerprint mapping for the new signature.
        let root = make_tempdir("fingerprint-mtime-bump")?;
        write_file(
            &root.join("src/foo.rs"),
            "pub fn discount(amount: i32, threshold: i32) -> bool { amount >= threshold }\n",
        )?;

        let cold = inventory_classified_seams_at(&root)?;
        if cold.is_empty() {
            return Err("cold path should classify at least one seam from foo.rs".into());
        }
        let cold_key = workspace_cache_key_at_with_config(&root, &RiprConfig::default())?;

        // Doctor the old entry so serving it would be observable.
        let entries = list_cache_entries(&root)?;
        if entries.len() != 1 {
            return Err(format!(
                "expected exactly 1 cache entry, got {}",
                entries.len()
            ));
        }
        // Seed a valid alternate payload through the actual writer. Integrity is not authenticity:
        // an authorized writer can recompute a checksum; this remains an observable cache-hit control.
        let state = collect_workspace_state(&root, &RiprConfig::default())?;
        let key = state.cache_key();
        let cache = RepoSeamFactCache::at(&root);
        cache.store_classified_seams_with_limit(&key, &[], None, 10)?;

        // Change the content and force a distinct mtime so the new
        // signature cannot collide with the old one through mtime
        // granularity.
        let original_mtime = std::fs::metadata(root.join("src/foo.rs"))
            .and_then(|metadata| metadata.modified())
            .map_err(|err| format!("stat mtime: {err}"))?;
        write_file(
            &root.join("src/foo.rs"),
            "pub fn discount(amount: i32, threshold: i32) -> bool { amount <= threshold }\n",
        )?;
        let file = std::fs::File::options()
            .write(true)
            .open(root.join("src/foo.rs"))
            .map_err(|err| format!("open for set_modified: {err}"))?;
        file.set_modified(original_mtime + Duration::from_secs(2))
            .map_err(|err| format!("set_modified: {err}"))?;

        let rerun = inventory_classified_seams_at(&root)?;
        if rerun.is_empty() {
            return Err(
                "mtime-bumped content change must invalidate the fingerprint mapping and recompute"
                    .into(),
            );
        }

        let new_key = workspace_cache_key_at_with_config(&root, &RiprConfig::default())?;
        if new_key == cold_key {
            return Err("content change with mtime bump must produce a new cache key".into());
        }
        match corpus_fingerprint(&root, &[PathBuf::from("src/foo.rs")]) {
            Some(new_fingerprint) => {
                let stored = RepoCorpusFingerprintCache::at(&root).lookup(&root, &new_fingerprint);
                if stored.as_deref() != Some(new_key.files_content_hash.as_str()) {
                    return Err(format!(
                        "rerun should store the new fingerprint mapping, got {stored:?}"
                    ));
                }
            }
            // #3848: with no content-change witness no signature is
            // produced, so no mapping is refreshed and the next run reads
            // the corpus. The rerun assertions above already established
            // that this path returns the recomputed result.
            None => {
                if cfg!(unix) {
                    return Err(
                        "unix carries a content-change witness and must sign a stat-able corpus"
                            .into(),
                    );
                }
            }
        }

        let _ = std::fs::remove_dir_all(&root);
        Ok(())
    }

    #[test]
    fn given_size_change_with_preserved_mtime_when_key_is_resolved_then_key_changes()
    -> Result<(), String> {
        let _seam_limit_mutators = hold_seam_limit_mutators();
        // A size change alone (mtime preserved) must invalidate the
        // fingerprint, so the resolved key reflects the new content.
        let root = make_tempdir("fingerprint-size-change")?;
        write_file(
            &root.join("src/foo.rs"),
            "pub fn discount(amount: i32, threshold: i32) -> bool { amount >= threshold }\n",
        )?;
        let cold_key = workspace_cache_key_at_with_config(&root, &RiprConfig::default())?;

        let original_mtime = std::fs::metadata(root.join("src/foo.rs"))
            .and_then(|metadata| metadata.modified())
            .map_err(|err| format!("stat mtime: {err}"))?;
        write_file(
            &root.join("src/foo.rs"),
            "pub fn discount(amount: i32, threshold: i32) -> bool { amount >= threshold || amount < 0 }\n",
        )?;
        let file = std::fs::File::options()
            .write(true)
            .open(root.join("src/foo.rs"))
            .map_err(|err| format!("open for set_modified: {err}"))?;
        file.set_modified(original_mtime)
            .map_err(|err| format!("set_modified: {err}"))?;

        let new_key = workspace_cache_key_at_with_config(&root, &RiprConfig::default())?;
        if new_key == cold_key {
            return Err(
                "size change with preserved mtime must invalidate the fingerprint and change the key"
                    .into(),
            );
        }

        let _ = std::fs::remove_dir_all(&root);
        Ok(())
    }

    #[test]
    fn given_changed_signature_during_read_when_mapping_store_runs_then_nothing_is_stored()
    -> Result<(), String> {
        let _seam_limit_mutators = hold_seam_limit_mutators();
        // The store guard: if the corpus signature changed between the
        // pre-read fingerprint and the end of the content read, the
        // mapping must NOT be stored — a fingerprint may never be paired
        // with a hash derived from a differently-signed corpus.
        let root = make_tempdir("fingerprint-guard")?;
        write_file(
            &root.join("src/foo.rs"),
            "pub fn discount(amount: i32, threshold: i32) -> bool { amount >= threshold }\n",
        )?;
        let corpus = scan_corpus_fingerprint(&root, &RiprConfig::default())?;
        let rust_files = corpus.analyzable;
        let pre_fingerprint = corpus.fingerprint;
        let state = collect_workspace_state_from_files(&root, &RiprConfig::default(), rust_files)?;
        let key = state.cache_key();

        // Simulate a mid-read corpus change: the hashed file itself has a
        // new signature at store time, so the pre-read fingerprint no
        // longer describes the state of the corpus on disk.
        write_file(
            &root.join("src/foo.rs"),
            "pub fn discount(amount: i32, threshold: i32) -> bool { amount >= threshold || amount < 0 }\n",
        )?;

        store_corpus_fingerprint_mapping(
            &state,
            pre_fingerprint.clone(),
            &key,
            &mut FileFactCacheStats::zero_work(),
        );
        let Some(fingerprint) = pre_fingerprint else {
            // #3848: with no content-change witness there is no pre-read
            // signature, so the store is skipped before this guard is
            // reached and nothing can be written either way.
            if cfg!(unix) {
                return Err(
                    "unix carries a content-change witness and must produce a pre-read signature"
                        .into(),
                );
            }
            let _ = std::fs::remove_dir_all(&root);
            return Ok(());
        };
        let stored = RepoCorpusFingerprintCache::at(&root).lookup(&root, &fingerprint);
        if stored.is_some() {
            return Err(format!(
                "mapping must not be stored when the signature changed during the read, got {stored:?}"
            ));
        }

        let _ = std::fs::remove_dir_all(&root);
        Ok(())
    }

    #[test]
    fn given_fingerprint_store_unwritable_when_inventory_runs_then_analysis_still_returns()
    -> Result<(), String> {
        // The fingerprint layer is best-effort: when its directory cannot
        // be created (a file sits at its path), lookup misses and store
        // fails, but analysis must proceed exactly as before.
        let root = make_tempdir("fingerprint-storefail")?;
        write_file(
            &root.join("src/foo.rs"),
            "pub fn discount(amount: i32, threshold: i32) -> bool { amount >= threshold }\n",
        )?;
        let blocker = root
            .join("target")
            .join("ripr")
            .join("cache")
            .join("repo-corpus-fingerprint");
        write_file(&blocker, "not a directory")?;

        let result = inventory_classified_seams_at(&root)?;
        if result.is_empty() {
            return Err(
                "inventory should return real seams even when the fingerprint cache is unwritable"
                    .into(),
            );
        }

        let _ = std::fs::remove_dir_all(&root);
        Ok(())
    }

    fn run_collect_with_family_failures(
        root: &Path,
    ) -> Result<(ClassifiedSeamsReport, FileFactCacheStats), String> {
        let mut failures = FileFactCacheStats::zero_work();
        let report = inventory_classified_seams_report_collect(
            root,
            &RiprConfig::default(),
            None,
            None,
            &mut failures,
        )?;
        Ok((report, failures))
    }

    /// #9633: a corpus-fingerprint store failure has a `{path, stage, error}`
    /// row, not only a stderr sentence; the healthy run has none.
    #[test]
    fn given_fingerprint_store_blocked_then_failure_row_names_stage() -> Result<(), String> {
        let root = make_tempdir("fingerprint-store-row")?;
        write_file(
            &root.join("src/foo.rs"),
            "pub fn discount(amount: i32, threshold: i32) -> bool { amount >= threshold }\n",
        )?;
        let (_, healthy) = run_collect_with_family_failures(&root)?;
        assert_eq!(healthy.store_errors, 0, "{:?}", healthy.store_failures);
        assert!(healthy.store_failures.is_empty());

        let fresh = make_tempdir("fingerprint-store-row-blocked")?;
        write_file(
            &fresh.join("src/foo.rs"),
            "pub fn discount(amount: i32, threshold: i32) -> bool { amount >= threshold }\n",
        )?;
        write_file(
            &fresh
                .join("target")
                .join("ripr")
                .join("cache")
                .join("repo-corpus-fingerprint"),
            "not a directory",
        )?;
        let (report, failures) = run_collect_with_family_failures(&fresh)?;
        assert!(!report.classified.is_empty(), "analysis must still run");
        let rows = file_fact_store_failure_rows(&failures);
        // The fingerprint store exists only where a stat signature has a
        // content-change witness (unix ctime, #3848). Elsewhere
        // `corpus_fingerprint` is `None`, the store is never reached, and the
        // honest result is no row at all, not a fabricated one (#10344).
        let fingerprinted =
            crate::analysis::seam_cache::corpus_fingerprint(&fresh, &[PathBuf::from("src/foo.rs")])
                .is_some();
        assert_eq!(fingerprinted, cfg!(unix), "platform rule changed");
        if !fingerprinted {
            assert!(rows.is_empty(), "{rows:?}");
            assert_eq!(failures.store_errors, 0);
            let _ = std::fs::remove_dir_all(&root);
            let _ = std::fs::remove_dir_all(&fresh);
            return Ok(());
        }
        assert_eq!(rows.len(), 1, "{rows:?}");
        assert_eq!(rows[0]["path"], "repo-corpus-fingerprint");
        assert_eq!(rows[0]["stage"], "corpus_fingerprint_store");
        assert!(
            rows[0]["error"]
                .as_str()
                .is_some_and(|error| error.contains("corpus fingerprint cache dir")),
            "{rows:?}"
        );
        assert_eq!(failures.store_errors, 1);
        let _ = std::fs::remove_dir_all(&root);
        let _ = std::fs::remove_dir_all(&fresh);
        Ok(())
    }

    /// #9633: a classified-seam store failure has its own row and stage.
    #[test]
    fn given_classified_seam_store_blocked_then_failure_row_names_stage() -> Result<(), String> {
        let root = make_tempdir("classified-store-row")?;
        write_file(
            &root.join("src/foo.rs"),
            "pub fn discount(amount: i32, threshold: i32) -> bool { amount >= threshold }\n",
        )?;
        let cache = root.join("target").join("ripr").join("cache");
        write_file(&cache.join("repo-seam-facts"), "not a directory")?;
        let (report, failures) = run_collect_with_family_failures(&root)?;
        assert!(!report.classified.is_empty(), "analysis must still run");
        let rows = file_fact_store_failure_rows(&failures);
        assert_eq!(rows.len(), 1, "{rows:?}");
        assert_eq!(rows[0]["path"], "repo-seam-facts");
        assert_eq!(rows[0]["stage"], "classified_seam_store");
        assert_eq!(failures.store_errors, 1);
        let receipt = cache_family_store_receipt(&failures);
        assert_eq!(receipt["store_errors"], 1);
        assert_eq!(
            receipt["store_failures"][0]["stage"],
            "classified_seam_store"
        );
        assert_eq!(receipt["store_failures_dropped"], 0);
        let _ = std::fs::remove_dir_all(&root);
        Ok(())
    }

    /// #9633: the family receipt reuses the 32-row cap and dropped count.
    #[test]
    fn cache_family_store_receipt_is_capped_with_dropped_count() {
        let mut stats = FileFactCacheStats::zero_work();
        for index in 0..40 {
            stats.record_store_failure(
                PathBuf::from(CLASSIFIED_SEAM_STORE_FAILURE_PATH),
                FileFactStoreError {
                    stage: FileFactStoreStage::ClassifiedSeamStore,
                    message: format!("failure {index}"),
                },
            );
        }
        let receipt = cache_family_store_receipt(&stats);
        assert_eq!(receipt["store_errors"], 40);
        assert_eq!(receipt["store_failures"].as_array().map(Vec::len), Some(32));
        assert_eq!(receipt["store_failures_dropped"], 8);
        let healthy = cache_family_store_receipt(&FileFactCacheStats::zero_work());
        assert_eq!(healthy["store_errors"], 0);
        assert_eq!(healthy["store_failures"], serde_json::json!([]));
    }

    #[test]
    fn given_corrupt_cache_entry_when_inventory_runs_then_uncached_path_computes_without_failure()
    -> Result<(), String> {
        let _seam_limit_mutators = hold_seam_limit_mutators();
        let root = make_tempdir("corrupt-recover")?;
        write_file(
            &root.join("src/foo.rs"),
            "pub fn discount(amount: i32, threshold: i32) -> bool { amount >= threshold }\n",
        )?;

        // Pre-populate the cache file (under the exact key the
        // inventory will compute) with garbage so the loader returns
        // `CorruptIgnored` and the inventory falls through to compute.
        let state = collect_workspace_state(&root, &RiprConfig::default())?;
        let key = state.cache_key();
        let dir = cache_dir_under(&root);
        std::fs::create_dir_all(&dir).map_err(|err| format!("mkdir {}: {err}", dir.display()))?;
        let entry = dir.join(key.filename());
        std::fs::write(&entry, b"{not valid json")
            .map_err(|err| format!("write corrupt entry: {err}"))?;

        // Inventory must still return real classified seams.
        let result = inventory_classified_seams_at(&root)?;
        if result.is_empty() {
            return Err("inventory should compute real seams when cache is corrupt".into());
        }

        let _ = std::fs::remove_dir_all(&root);
        Ok(())
    }

    #[test]
    fn given_cache_store_fails_when_inventory_runs_then_analysis_result_is_still_returned()
    -> Result<(), String> {
        let _seam_limit_mutators = hold_seam_limit_mutators();
        let root = make_tempdir("storefail")?;
        write_file(
            &root.join("src/foo.rs"),
            "pub fn discount(amount: i32, threshold: i32) -> bool { amount >= threshold }\n",
        )?;

        // Reserve the path the cache would write to as a *directory*.
        // `std::fs::write` to a path that is a directory fails on
        // both POSIX and Windows; the inventory must still return
        // its in-memory result.
        let state = collect_workspace_state(&root, &RiprConfig::default())?;
        let key = state.cache_key();
        let dir = cache_dir_under(&root);
        std::fs::create_dir_all(dir.join(key.filename()))
            .map_err(|err| format!("mkdir conflict path: {err}"))?;

        let result = inventory_classified_seams_at(&root)?;
        if result.is_empty() {
            return Err("inventory should return real seams even when cache write fails".into());
        }

        let _ = std::fs::remove_dir_all(&root);
        Ok(())
    }

    #[test]
    fn given_cached_classified_seams_when_related_test_changes_then_inventory_recomputes()
    -> Result<(), String> {
        let _seam_limit_mutators = hold_seam_limit_mutators();
        // Pins the P1 invalidation contract end-to-end: a test-only
        // edit (no production change, no .ripr/* change) must bypass
        // the cache so stale TestGripEvidence cannot leak through.
        // Companion to the seam_cache::tests unit test that pins it
        // at the key derivation level.
        let root = make_tempdir("test-edit-invalidates")?;
        write_file(
            &root.join("src/foo.rs"),
            "pub fn discount(amount: i32, threshold: i32) -> bool { amount >= threshold }\n",
        )?;
        write_file(
            &root.join("tests/foo_test.rs"),
            "#[test] fn smoke() { assert_eq!(1, 1); }\n",
        )?;

        // Cold pass — populates the cache.
        let cold = inventory_classified_seams_at(&root)?;
        if cold.is_empty() {
            return Err("cold path should classify at least one seam".into());
        }

        // Poison the cached envelope's payload. If the next run reads
        // this file (i.e. the test edit did *not* change the key), it
        // will return [] and we'll see it.
        let entries = list_cache_entries(&root)?;
        if entries.len() != 1 {
            return Err(format!(
                "expected exactly 1 cache entry after cold pass, got {}",
                entries.len()
            ));
        }
        let state = collect_workspace_state(&root, &RiprConfig::default())?;
        let key = state.cache_key();
        RepoSeamFactCache::at(&root).store_classified_seams_with_limit(&key, &[], None, 10)?;

        // Edit only the test file — production untouched, no .ripr/*
        // files involved. This must change the cache key so the
        // poisoned entry is bypassed.
        write_file(
            &root.join("tests/foo_test.rs"),
            "#[test] fn smoke() { assert!(super::discount(10, 5)); }\n",
        )?;

        let warm = inventory_classified_seams_at(&root)?;
        if warm.is_empty() {
            return Err(
                "test-only edit must invalidate the classified seam cache; got the poisoned \
                 empty entry, meaning stale TestGripEvidence would have leaked through"
                    .into(),
            );
        }

        // Sanity: a second cache file should now exist (under the new
        // key), not just the poisoned one.
        let entries_after = list_cache_entries(&root)?;
        if entries_after.len() < 2 {
            return Err(format!(
                "expected at least 2 cache entries after test-file edit (poisoned + recomputed), \
                 got {}",
                entries_after.len()
            ));
        }

        let _ = std::fs::remove_dir_all(&root);
        Ok(())
    }

    #[test]
    fn given_test_intent_or_suppressions_change_when_inventory_runs_then_cache_key_changes()
    -> Result<(), String> {
        let _seam_limit_mutators = hold_seam_limit_mutators();
        let root = make_tempdir("intentkey")?;
        write_file(
            &root.join("src/foo.rs"),
            "pub fn discount(amount: i32, threshold: i32) -> bool { amount >= threshold }\n",
        )?;

        let baseline = collect_workspace_state(&root, &RiprConfig::default())?.cache_key();

        // Add a `.ripr/test_intent.toml` and re-derive the key.
        write_file(
            &root.join(".ripr/test_intent.toml"),
            concat!(
                "[[test]]\n",
                "name = \"smoke\"\n",
                "owner = \"src/foo.rs\"\n",
                "intent = \"smoke\"\n",
                "reason = \"bar\"\n"
            ),
        )?;
        let with_intent = collect_workspace_state(&root, &RiprConfig::default())?.cache_key();
        if baseline.test_intent_hash == with_intent.test_intent_hash {
            return Err("adding test_intent.toml should change test_intent_hash".into());
        }
        if baseline.filename() == with_intent.filename() {
            return Err("adding test_intent.toml should change cache filename".into());
        }

        // Add `.ripr/suppressions.toml` and re-derive again.
        write_file(
            &root.join(".ripr/suppressions.toml"),
            concat!(
                "[[suppression]]\n",
                "kind = \"exposure_gap\"\n",
                "owner = \"src/foo.rs\"\n",
                "reason = \"bar\"\n"
            ),
        )?;
        let with_both = collect_workspace_state(&root, &RiprConfig::default())?.cache_key();
        if with_intent.suppressions_hash == with_both.suppressions_hash {
            return Err("adding suppressions.toml should change suppressions_hash".into());
        }
        if with_intent.filename() == with_both.filename() {
            return Err("adding suppressions.toml should change cache filename".into());
        }

        let _ = std::fs::remove_dir_all(&root);
        Ok(())
    }

    // ---- seam_limit cache-roundtrip integration test (Slice B) ------------
    //
    // Anti-regression test: a capped cold run stores limit_info; a second run
    // (cache hit, same workspace + same limit) must STILL return
    // seam_limit_applied, NOT complete. This is the entire point of Slice B.

    // The cache-roundtrip integration test is covered by the cli_smoke test
    // `check_repo_exposure_json_cache_roundtrip_preserves_seam_limit_applied`
    // which exercises the full binary pipeline with RIPR_REPO_EXPOSURE_SEAM_LIMIT=1.
    // Here we test the internal store/load round-trip at the cache module level
    // without touching process env (to stay within unsafe_code=forbid).
    #[test]
    fn capped_cold_run_stores_limit_info_and_warm_run_returns_seam_limit_applied()
    -> Result<(), String> {
        let _seam_limit_mutators = hold_seam_limit_mutators();
        use super::super::seam_cache::CLASSIFIED_SEAM_CACHE_STORE_LIMIT;
        use super::super::seam_cache::{CacheLoad, CachedSeamLimitInfo, RepoSeamFactCache};
        let root = make_tempdir("cache-roundtrip-seam-limit")?;
        write_file(
            &root.join("src/foo.rs"),
            "pub fn check_a(x: i32) -> bool { x > 0 }\n\
             pub fn check_b(x: i32) -> bool { x < 0 }\n",
        )?;
        // Collect the workspace state so we can derive the key.
        let state = collect_workspace_state(&root, &RiprConfig::default())?;
        let key = state.cache_key();
        let cache_dir = cache_dir_under(&root);
        let cache = RepoSeamFactCache::at_dir(cache_dir.clone());
        // Simulate what a capped cold run would store: 1 seam analyzed, 2 total.
        let cold_limit = CachedSeamLimitInfo {
            analyzed: 1,
            total: 2,
            source: SeamLimitSource::Configured,
        };
        // We'll store an empty seam list with the limit_info to keep the test
        // lightweight (we're testing the store/load round-trip, not classification).
        cache
            .store_classified_seams_with_limit(
                &key,
                &[],
                Some(&cold_limit),
                CLASSIFIED_SEAM_CACHE_STORE_LIMIT,
            )
            .map_err(|err| format!("store capped cold run: {err}"))?;

        // Warm load (same key) must return the limit_info, NOT None.
        let result = match cache.load_classified_seams(&key) {
            CacheLoad::Hit((_, warm_limit)) => match warm_limit {
                None => Err(
                    "warm cache hit after capped cold run must return Some(limit_info), \
                         not None — a None would incorrectly signal run_status=complete"
                        .to_string(),
                ),
                Some(li) => {
                    if li.analyzed != cold_limit.analyzed {
                        Err(format!(
                            "warm limit_info.analyzed ({}) must match cold ({})",
                            li.analyzed, cold_limit.analyzed
                        ))
                    } else if li.total != cold_limit.total {
                        Err(format!(
                            "warm limit_info.total ({}) must match cold ({})",
                            li.total, cold_limit.total
                        ))
                    } else if li.source.as_str() != cold_limit.source.as_str() {
                        Err(format!(
                            "warm limit_info.source ({}) must match cold ({})",
                            li.source.as_str(),
                            cold_limit.source.as_str()
                        ))
                    } else {
                        Ok(())
                    }
                }
            },
            other => Err(format!("expected Hit on warm cache, got {other:?}")),
        };
        let _ = std::fs::remove_dir_all(&root);
        result
    }

    // ---- seam_limit_source unit tests (Slice B) ----------------------------

    #[test]
    fn seam_limit_source_as_str_returns_correct_strings() {
        assert_eq!(SeamLimitSource::Default.as_str(), "default");
        assert_eq!(SeamLimitSource::Configured.as_str(), "configured");
    }

    #[test]
    fn parse_seam_limit_zero_returns_none() {
        // "0" is the opt-out value: unbounded.
        assert_eq!(
            parse_seam_limit(REPO_EXPOSURE_SEAM_LIMIT_ENV, "0"),
            Ok(None)
        );
    }

    #[test]
    fn parse_seam_limit_positive_returns_some() {
        assert_eq!(
            parse_seam_limit(REPO_EXPOSURE_SEAM_LIMIT_ENV, "7500"),
            Ok(Some(7500))
        );
    }

    #[test]
    fn apply_repo_exposure_seam_limit_below_cap_returns_none() -> Result<(), String> {
        // Build a tiny seam vec; limit >> vec size → no truncation.
        let path = PathBuf::from("src/a.rs");
        let source = "pub fn check(x: i32) -> bool { x > 0 }\n";
        let index = index_from_files(&[(path.clone(), source)])?;
        let mut seams = inventory_seams_from_index(&[path], &index);
        let result = apply_repo_exposure_seam_limit_for_test(
            &mut seams,
            Some((999_999, SeamLimitSource::Configured)),
        );
        if result.is_some() {
            return Err(format!(
                "below-cap inventory should produce None limit_info, got {result:?}"
            ));
        }
        Ok(())
    }

    // ---- bounded seam inventory (issue #4997) ------------------------
    //
    // The finite-limit production path must retain at most K seam objects
    // plus a small dedup bound while reporting the exact unique total, and
    // its retained prefix must equal the legacy full-materialization
    // oracle. These tests pin the bounded constructor to that oracle.

    fn synthetic_seam(
        file: &str,
        owner: &str,
        kind: &str,
        offset: usize,
    ) -> Result<RepoSeam, String> {
        Ok(RepoSeam::new(
            file,
            owner,
            SeamKind::from_str(kind).ok_or_else(|| format!("unknown kind {kind}"))?,
            offset,
            1,
            "synthetic()",
            RequiredDiscriminator::BoundaryValue {
                description: "synthetic".to_string(),
            },
            ExpectedSink::SideEffect,
        ))
    }

    fn bounded_probe_sources() -> Vec<(PathBuf, &'static str)> {
        vec![
            (
                PathBuf::from("src/z_last.rs"),
                "pub fn zeta(x: i32) -> bool { x > 0 }\n",
            ),
            (
                PathBuf::from("src/m_mid.rs"),
                "pub fn mu_a(x: i32) -> bool { x > 1 }\npub fn mu_b(x: i32) -> bool { x < 1 }\n",
            ),
            (
                PathBuf::from("src/a_first.rs"),
                "pub fn alpha(x: i32) -> bool { x > 2 }\n",
            ),
        ]
    }

    fn legacy_oracle(
        files: &[(PathBuf, &str)],
        order: &[usize],
    ) -> Result<(crate::analysis::rust_index::RustIndex, Vec<RepoSeam>), String> {
        let index = index_from_files(files)?;
        let paths: Vec<PathBuf> = order.iter().map(|&i| files[i].0.clone()).collect();
        let seams = inventory_seams_from_index(&paths, &index);
        Ok((index, seams))
    }

    /// Fixed-seed shuffle (LCG): deterministic without new dependencies.
    fn shuffled_order(len: usize, mut seed: u64) -> Vec<usize> {
        let mut order: Vec<usize> = (0..len).collect();
        for i in (1..len).rev() {
            seed = seed
                .wrapping_mul(6364136223846793005)
                .wrapping_add(1442695040888963407);
            order.swap(i, (seed >> 33) as usize % (i + 1));
        }
        order
    }

    #[test]
    fn bounded_matches_legacy_across_limits_and_orders() -> Result<(), String> {
        let files = bounded_probe_sources();
        let orders = vec![
            (0..files.len()).collect::<Vec<_>>(),
            (0..files.len()).rev().collect::<Vec<_>>(),
            shuffled_order(files.len(), 0x4997),
        ];
        for order in &orders {
            let (index, legacy) = legacy_oracle(&files, order)?;
            let total = legacy.len();
            if total == 0 {
                return Err("probe fixture must yield seams".to_string());
            }
            let limits: Vec<Option<usize>> = vec![
                None,
                Some(total + 100),
                Some(total),
                Some(total - 1),
                Some(1),
                Some(0),
            ];
            for limit in limits {
                let paths: Vec<PathBuf> = order.iter().map(|&i| files[i].0.clone()).collect();
                let bounded = inventory_seams_from_index_bounded(&paths, &index, limit)?;
                let expected: Vec<RepoSeam> = match limit {
                    None => legacy.clone(),
                    Some(k) => legacy.iter().take(k).cloned().collect(),
                };
                if bounded.seams != expected {
                    return Err(format!(
                        "order {order:?} limit {limit:?}: retained prefix must equal legacy oracle"
                    ));
                }
                if bounded.total_unique != total {
                    return Err(format!(
                        "order {order:?} limit {limit:?}: total_unique {} must equal legacy {total}",
                        bounded.total_unique
                    ));
                }
                if let Some(k) = limit
                    && bounded.peak_retained > k
                {
                    return Err(format!(
                        "order {order:?} limit {k}: peak_retained {} exceeds K",
                        bounded.peak_retained
                    ));
                }
            }
        }
        Ok(())
    }

    #[test]
    fn bounded_first_seam_discovered_last() -> Result<(), String> {
        // Canonical-first seam lives in src/a_first.rs, discovered last in
        // this order; K=1 must still retain exactly the legacy head.
        let files = bounded_probe_sources();
        let order = vec![0, 1, 2];
        let (index, legacy) = legacy_oracle(&files, &order)?;
        if legacy.is_empty() {
            return Err("probe fixture must yield seams".to_string());
        }
        if legacy[0].file() != PathBuf::from("src/a_first.rs").as_path() {
            return Err("fixture must sort src/a_first.rs first".to_string());
        }
        let paths: Vec<PathBuf> = order.iter().map(|&i| files[i].0.clone()).collect();
        let bounded = inventory_seams_from_index_bounded(&paths, &index, Some(1))?;
        if bounded.seams != legacy[..1] {
            return Err("K=1 must retain exactly the legacy head seam".to_string());
        }
        Ok(())
    }

    #[test]
    fn bounded_matches_legacy_on_error_path_twins() -> Result<(), String> {
        // The bounded walker must drop the same error-path twin shapes the
        // legacy walker drops; a bounded copy without the twin filter would
        // retain seams the legacy oracle never emits.
        let files = vec![(
            PathBuf::from("src/err.rs"),
            "pub fn load(flag: bool) -> Result<i32, String> {\n    if flag {\n        return Err(String::from(\"bad\"));\n    }\n    Ok(0)\n}\n",
        )];
        let index = index_from_files(&files)?;
        let facts = index
            .files()
            .get(&files[0].0)
            .ok_or("fixture file missing from index")?;
        let twins =
            crate::analysis::rust_index::error_path_twins(&facts.probe_shapes, &facts.source);
        if !twins.contains(&true) {
            return Err("fixture must yield at least one error-path twin".to_string());
        }
        let (_, legacy) = legacy_oracle(&files, &[0])?;
        for limit in [None, Some(legacy.len()), Some(1)] {
            let bounded = inventory_seams_from_index_bounded(&[files[0].0.clone()], &index, limit)?;
            let expected: Vec<RepoSeam> = match limit {
                None => legacy.clone(),
                Some(k) => legacy.iter().take(k).cloned().collect(),
            };
            if bounded.seams != expected {
                return Err(format!("limit {limit:?}: bounded must equal legacy oracle"));
            }
        }
        Ok(())
    }

    #[test]
    fn bounded_duplicate_shapes_do_not_consume_slots() -> Result<(), String> {
        // Same identity pushed twice must neither consume a second slot
        // nor inflate the total; a pre-dedup counter would report 8/6 here
        // instead of the correct 5/5 with 3 retained under K=3.
        let mut shapes = Vec::new();
        for (owner, offset) in [
            ("dup::a", 10),
            ("dup::b", 20),
            ("dup::c", 30),
            ("dup::d", 40),
            ("dup::e", 50),
        ] {
            shapes.push(synthetic_seam(
                "src/dup.rs",
                owner,
                "predicate_boundary",
                offset,
            )?);
        }
        shapes.push(synthetic_seam(
            "src/dup.rs",
            "dup::b",
            "predicate_boundary",
            20,
        )?);
        shapes.push(synthetic_seam(
            "src/dup.rs",
            "dup::d",
            "predicate_boundary",
            40,
        )?);
        shapes.push(synthetic_seam(
            "src/dup.rs",
            "dup::a",
            "predicate_boundary",
            10,
        )?);
        let bounded = bounded_seams_from_shapes_for_test(shapes, Some(3))?;
        if bounded.seams.len() != 3 {
            return Err(format!(
                "K=3 must retain 3 unique seams, got {}",
                bounded.seams.len()
            ));
        }
        if bounded.total_unique != 5 {
            return Err(format!(
                "total_unique must be 5 deduplicated seams, got {}",
                bounded.total_unique
            ));
        }
        let owners: Vec<&str> = bounded.seams.iter().map(|seam| seam.owner()).collect();
        if owners != ["dup::a", "dup::b", "dup::c"] {
            return Err(format!("retained prefix must be [a, b, c], got {owners:?}"));
        }
        if bounded.peak_retained > 3 {
            return Err(format!(
                "peak_retained {} exceeds K=3",
                bounded.peak_retained
            ));
        }
        Ok(())
    }

    #[test]
    fn bounded_peak_stays_capped_on_high_cardinality() -> Result<(), String> {
        // 200 generated files cross several would-be batch windows; K=5
        // must report a peak of at most 5 while matching the legacy head.
        let files: Vec<(PathBuf, String)> = (0..200)
            .map(|i| {
                (
                    PathBuf::from(format!("src/gen_{i:03}.rs")),
                    format!("pub fn gen_{i}(x: i32) -> bool {{ x > {i} }}\n"),
                )
            })
            .collect();
        let borrowed: Vec<(PathBuf, &str)> = files
            .iter()
            .map(|(path, source)| (path.clone(), source.as_str()))
            .collect();
        let index = index_from_files(&borrowed)?;
        let paths: Vec<PathBuf> = borrowed.iter().map(|(path, _)| path.clone()).collect();
        let legacy = inventory_seams_from_index(&paths, &index);
        if legacy.len() < 100 {
            return Err(format!(
                "high-cardinality fixture must yield many seams, got {}",
                legacy.len()
            ));
        }
        let bounded = inventory_seams_from_index_bounded(&paths, &index, Some(5))?;
        if bounded.seams != legacy[..5] {
            return Err("K=5 must retain exactly the legacy head".to_string());
        }
        if bounded.total_unique != legacy.len() {
            return Err("total_unique must equal the legacy unique count".to_string());
        }
        if bounded.peak_retained > 5 {
            return Err(format!(
                "peak_retained {} exceeds K=5 over {} unique seams",
                bounded.peak_retained,
                legacy.len()
            ));
        }
        Ok(())
    }

    #[test]
    fn bounded_unlimited_equals_legacy_exactly() -> Result<(), String> {
        let files = bounded_probe_sources();
        let (index, legacy) = legacy_oracle(&files, &[0, 1, 2])?;
        let bounded = inventory_seams_from_index_bounded(
            &files
                .iter()
                .map(|(path, _)| path.clone())
                .collect::<Vec<_>>(),
            &index,
            None,
        )?;
        if bounded.seams != legacy {
            return Err(
                "unlimited bounded inventory must equal the legacy vec exactly".to_string(),
            );
        }
        Ok(())
    }

    #[test]
    fn bounded_cancellation_fails_closed() -> Result<(), String> {
        use crate::analysis::cancellation::{
            AnalysisAbortKind, AnalysisCancellationToken, with_token,
        };
        let files = bounded_probe_sources();
        let (index, _) = legacy_oracle(&files, &[0, 1, 2])?;
        let paths: Vec<PathBuf> = files.iter().map(|(path, _)| path.clone()).collect();
        // Control: uncancelled token walks fine.
        let calm = AnalysisCancellationToken::new();
        let ok = with_token(&calm, || {
            inventory_seams_from_index_bounded(&paths, &index, Some(1))
        });
        if ok.is_err() {
            return Err("uncancelled walk must succeed".to_string());
        }
        // Pre-cancelled token must fail closed before publishing anything.
        let fired = AnalysisCancellationToken::new();
        if !fired.cancel(AnalysisAbortKind::Cancelled) {
            return Err("test token must accept cancellation".to_string());
        }
        let refused = with_token(&fired, || {
            inventory_seams_from_index_bounded(&paths, &index, Some(1))
        });
        if refused.is_ok() {
            return Err("cancelled walk must fail closed, not publish a prefix".to_string());
        }
        Ok(())
    }

    #[test]
    fn apply_repo_exposure_seam_limit_above_cap_returns_some_with_configured_source()
    -> Result<(), String> {
        // Two seams; cap at 1 → truncation.
        let path = PathBuf::from("src/b.rs");
        let source = r#"
pub fn check_a(x: i32) -> bool { x > 0 }
pub fn check_b(x: i32) -> bool { x < 0 }
"#;
        let index = index_from_files(&[(path.clone(), source)])?;
        let mut seams = inventory_seams_from_index(&[path], &index);
        if seams.len() < 2 {
            return Ok(()); // can't test truncation without at least 2 seams
        }
        let total_before = seams.len();
        let result = apply_repo_exposure_seam_limit_for_test(
            &mut seams,
            Some((1, SeamLimitSource::Configured)),
        );
        let info = result.ok_or("expected Some(SeamLimitInfo) for above-cap run")?;
        assert_eq!(info.analyzed, 1, "analyzed should be 1");
        assert_eq!(
            info.total, total_before,
            "total should be pre-truncation count"
        );
        assert_eq!(
            info.source,
            SeamLimitSource::Configured,
            "env-set limit should be Configured"
        );
        assert_eq!(seams.len(), 1, "seams should be truncated to 1");
        Ok(())
    }

    #[test]
    fn apply_repo_exposure_seam_limit_above_cap_returns_some_with_default_source()
    -> Result<(), String> {
        // Same truncation test, but with Default source (env var unset).
        let path = PathBuf::from("src/b2.rs");
        let source = r#"
pub fn check_a(x: i32) -> bool { x > 0 }
pub fn check_b(x: i32) -> bool { x < 0 }
"#;
        let index = index_from_files(&[(path.clone(), source)])?;
        let mut seams = inventory_seams_from_index(&[path], &index);
        if seams.len() < 2 {
            return Ok(());
        }
        let result = apply_repo_exposure_seam_limit_for_test(
            &mut seams,
            Some((1, SeamLimitSource::Default)),
        );
        let info = result.ok_or("expected Some(SeamLimitInfo) for default-cap run")?;
        assert_eq!(
            info.source,
            SeamLimitSource::Default,
            "default limit should be Default"
        );
        Ok(())
    }

    #[test]
    fn apply_repo_exposure_seam_limit_opt_out_none_returns_none_for_any_size() -> Result<(), String>
    {
        // None limit → unbounded opt-out: no truncation.
        let path = PathBuf::from("src/c.rs");
        let source = r#"
pub fn check_a(x: i32) -> bool { x > 0 }
pub fn check_b(x: i32) -> bool { x < 0 }
"#;
        let index = index_from_files(&[(path.clone(), source)])?;
        let mut seams = inventory_seams_from_index(&[path], &index);
        let result = apply_repo_exposure_seam_limit_for_test(&mut seams, None);
        assert!(
            result.is_none(),
            "None limit (opt-out) should return None (unbounded), got {result:?}"
        );
        Ok(())
    }

    // -- Pilot seam budget tests ---------------------------------------------

    #[test]
    fn built_in_inventory_default_is_the_product_cap_without_a_pilot_guard() {
        // No lib test holds `PilotInventoryDefault`, so non-pilot callers keep
        // the product default; an explicit value still wins and is configured.
        if std::env::var_os(REPO_EXPOSURE_SEAM_LIMIT_ENV).is_none() {
            assert_eq!(
                repo_exposure_seam_limit(),
                Ok(Some((
                    DEFAULT_REPO_EXPOSURE_SEAM_LIMIT,
                    SeamLimitSource::Default
                )))
            );
        }
        assert_eq!(
            seam_limit_from_env(REPO_EXPOSURE_SEAM_LIMIT_ENV, 2_000, Ok("7".to_string())),
            Ok(Some((7, SeamLimitSource::Configured)))
        );
    }

    #[test]
    fn pilot_seam_budget_default_constant_is_smaller_than_repo_exposure_cap() {
        // DEFAULT_PILOT_SEAM_BUDGET must be ≤ DEFAULT_REPO_EXPOSURE_SEAM_LIMIT
        // so the pilot budget can never produce a larger artifact than the
        // repo-exposure default.
        // Enforce the compile-time invariant: pilot budget must not exceed
        // the repo-exposure default cap.
        const _: () = assert!(
            DEFAULT_PILOT_SEAM_BUDGET <= DEFAULT_REPO_EXPOSURE_SEAM_LIMIT,
            "pilot budget must not exceed the repo-exposure seam limit"
        );
        assert_eq!(DEFAULT_PILOT_SEAM_BUDGET, 2_000);
    }

    // #12421: the cache export input-witness refused with `changed: seam
    // limit` on the Windows nightly because another in-process test moved the
    // process-wide pilot default (0 -> the pilot budget -> 0) between the
    // export's two key reads. This test pins the serialization contract the
    // fix relies on: a held cap guard excludes every other mutator until it
    // drops, so the effective limit is stable while an analysis runs.

    #[test]
    fn pilot_default_guard_excludes_concurrent_mutators_until_dropped() -> Result<(), String> {
        // Anchor the base value under the lock: while the mutator lock is
        // free the cap always equals the restored base, so this anchor is
        // stable even when sibling tests churn the cap in parallel.
        let before = {
            let _anchor = hold_seam_limit_mutators();
            PILOT_INVENTORY_DEFAULT.load(Ordering::Relaxed)
        };
        let pilot = PilotInventoryDefault::enter()?;
        let held = PILOT_INVENTORY_DEFAULT.load(Ordering::Relaxed);

        // A second pilot from another thread must wait for the pilot
        // guard instead of swapping the cap under it. The acquisition signal
        // is the discriminator, not a sampled value: a completed and restored
        // transient would sample equal to `held`.
        let (pilot_acquired, acquired) = std::sync::mpsc::channel();
        let second = std::thread::spawn(move || {
            let cap = PilotInventoryDefault::enter();
            let _ = pilot_acquired.send(PILOT_INVENTORY_DEFAULT.load(Ordering::Relaxed));
            std::thread::sleep(std::time::Duration::from_millis(100));
            drop(cap);
        });
        std::thread::sleep(std::time::Duration::from_millis(150));
        assert_eq!(
            PILOT_INVENTORY_DEFAULT.load(Ordering::Relaxed),
            held,
            "a concurrent pilot moved the process-wide cap while a pilot guard held it",
        );
        assert!(
            acquired
                .recv_timeout(std::time::Duration::from_secs(1))
                .is_err(),
            "the concurrent pilot acquired the cap while the pilot guard held it",
        );
        drop(pilot);
        if second.join().is_err() {
            return Err("second pilot thread panicked".to_string());
        }
        let restored = {
            let _anchor = hold_seam_limit_mutators();
            PILOT_INVENTORY_DEFAULT.load(Ordering::Relaxed)
        };
        assert_eq!(
            restored, before,
            "the guard chain must restore the anchored base value exactly",
        );
        Ok(())
    }

    #[test]
    fn seam_limit_mutator_hold_excludes_a_concurrent_pilot_enter() -> Result<(), String> {
        let before = {
            let _anchor = hold_seam_limit_mutators();
            PILOT_INVENTORY_DEFAULT.load(Ordering::Relaxed)
        };
        let hold = hold_seam_limit_mutators();
        let (pilot_entered, entered) = std::sync::mpsc::channel();
        let enter_thread = std::thread::spawn(move || {
            let guard = PilotInventoryDefault::enter();
            let _ = pilot_entered.send(guard.is_ok());
            drop(guard);
        });
        std::thread::sleep(std::time::Duration::from_millis(150));
        assert_eq!(
            PILOT_INVENTORY_DEFAULT.load(Ordering::Relaxed),
            before,
            "a concurrent pilot enter moved the cap while a reader held the mutator lock",
        );
        assert!(
            entered
                .recv_timeout(std::time::Duration::from_secs(1))
                .is_err(),
            "the concurrent pilot enter acquired the cap while the mutator hold excluded it",
        );
        drop(hold);
        if enter_thread.join().is_err() {
            return Err("enter thread panicked".to_string());
        }
        let restored = {
            let _anchor = hold_seam_limit_mutators();
            PILOT_INVENTORY_DEFAULT.load(Ordering::Relaxed)
        };
        assert_eq!(
            restored, before,
            "the completed enter and its drop must restore the anchored base value exactly",
        );
        Ok(())
    }

    #[test]
    fn pilot_seam_budget_env_zero_parses_as_unbounded() {
        // The same `parse_seam_limit` helper is shared for opt-out
        // (value "0" → None means no budget applied).
        assert_eq!(parse_seam_limit(PILOT_SEAM_BUDGET_ENV, "0"), Ok(None));
        assert_eq!(
            parse_seam_limit(PILOT_SEAM_BUDGET_ENV, "500"),
            Ok(Some(500))
        );
    }

    #[test]
    fn pilot_packet_budget_resolves_default_configured_and_opt_out() {
        let resolve = |value: Result<String, std::env::VarError>| {
            seam_limit_from_env(PILOT_PACKET_BUDGET_ENV, DEFAULT_PILOT_PACKET_BUDGET, value)
        };
        assert_eq!(
            resolve(Err(std::env::VarError::NotPresent)),
            Ok(Some((3, SeamLimitSource::Default)))
        );
        assert_eq!(
            resolve(Ok("12".to_string())),
            Ok(Some((12, SeamLimitSource::Configured)))
        );
        assert_eq!(resolve(Ok("0".to_string())), Ok(None));
        assert!(
            resolve(Ok("many".to_string()))
                .is_err_and(|error| error.starts_with("RIPR_PILOT_PACKET_BUDGET `many`"))
        );
    }

    #[test]
    fn apply_pilot_seam_budget_inner_truncates_when_above_limit() -> Result<(), String> {
        // Use the inner fn to avoid env-var dependency in the test.
        use super::seam_classification::ClassifiedSeam;
        use super::test_grip_evidence::TestGripEvidence;
        use crate::analysis::seams::{
            ExpectedSink, RequiredDiscriminator, SeamGripClass, SeamKind,
        };
        use crate::domain::{Confidence, StageEvidence, StageState};
        use std::path::PathBuf;

        let stage = |state| StageEvidence::new(state, Confidence::Unknown, String::new());

        let make_classified = |byte_offset: usize| -> ClassifiedSeam {
            let seam = RepoSeam::new(
                PathBuf::from("src/lib.rs"),
                format!("owner_{byte_offset}"),
                SeamKind::ReturnValue,
                byte_offset,
                1,
                "x".to_string(),
                RequiredDiscriminator::ReturnValue {
                    description: "x".to_string(),
                },
                ExpectedSink::ReturnValue,
            );
            let seam_id = seam.id().clone();
            ClassifiedSeam {
                seam,
                evidence: TestGripEvidence {
                    seam_id,
                    related_tests: Vec::new(),
                    reach: stage(StageState::Unknown),
                    unresolved_reach_limit: None,
                    activate: stage(StageState::Unknown),
                    propagate: stage(StageState::Unknown),
                    observe: stage(StageState::Unknown),
                    discriminate: stage(StageState::Unknown),
                    observed_values: Vec::new(),
                    missing_discriminators: Vec::new(),
                    statically_contradicted_related_tests: 0,
                    new_test_target: None,
                },
                class: SeamGripClass::Ungripped,
            }
        };

        let mut classified = vec![make_classified(0), make_classified(10), make_classified(20)];
        let info =
            apply_pilot_seam_budget_inner(&mut classified, 2, SeamLimitSource::Default, |_| false);
        let info = info.ok_or("should truncate and return Some when limit < total")?;
        if classified.len() != 2 {
            return Err(format!(
                "expected classified.len() == 2, got {}",
                classified.len()
            ));
        }
        if info.analyzed != 2 || info.total != 3 {
            return Err(format!(
                "expected analyzed=2 total=3, got analyzed={} total={}",
                info.analyzed, info.total
            ));
        }
        if info.source != SeamLimitSource::Default {
            return Err(format!(
                "expected SeamLimitSource::Default, got {:?}",
                info.source
            ));
        }

        // A kept seam past the cut survives in place of the last prefix
        // seam; the retained set stays in inventory order at the budget size.
        let mut classified = vec![make_classified(0), make_classified(10), make_classified(20)];
        let changed = make_classified(20).seam.id().clone();
        apply_pilot_seam_budget_inner(&mut classified, 2, SeamLimitSource::Default, |entry| {
            entry.seam.id() == &changed
        });
        let offsets: Vec<usize> = classified
            .iter()
            .map(|entry| entry.seam.byte_offset())
            .collect();
        if offsets != [0, 20] {
            return Err(format!("expected the kept seam to survive: {offsets:?}"));
        }
        Ok(())
    }

    #[test]
    fn apply_pilot_seam_budget_inner_returns_none_when_at_or_below_limit() {
        use super::seam_classification::ClassifiedSeam;
        use super::test_grip_evidence::TestGripEvidence;
        use crate::analysis::seams::{
            ExpectedSink, RequiredDiscriminator, SeamGripClass, SeamKind,
        };
        use crate::domain::{Confidence, StageEvidence, StageState};
        use std::path::PathBuf;

        let stage = |state| StageEvidence::new(state, Confidence::Unknown, String::new());

        let make_classified = |byte_offset: usize| -> ClassifiedSeam {
            let seam = RepoSeam::new(
                PathBuf::from("src/lib.rs"),
                format!("owner_{byte_offset}"),
                SeamKind::ReturnValue,
                byte_offset,
                1,
                "x".to_string(),
                RequiredDiscriminator::ReturnValue {
                    description: "x".to_string(),
                },
                ExpectedSink::ReturnValue,
            );
            let seam_id = seam.id().clone();
            ClassifiedSeam {
                seam,
                evidence: TestGripEvidence {
                    seam_id,
                    related_tests: Vec::new(),
                    reach: stage(StageState::Unknown),
                    unresolved_reach_limit: None,
                    activate: stage(StageState::Unknown),
                    propagate: stage(StageState::Unknown),
                    observe: stage(StageState::Unknown),
                    discriminate: stage(StageState::Unknown),
                    observed_values: Vec::new(),
                    missing_discriminators: Vec::new(),
                    statically_contradicted_related_tests: 0,
                    new_test_target: None,
                },
                class: SeamGripClass::Ungripped,
            }
        };

        let mut classified = vec![make_classified(0), make_classified(10)];
        let info =
            apply_pilot_seam_budget_inner(&mut classified, 5, SeamLimitSource::Default, |_| false);
        assert!(
            info.is_none(),
            "slice smaller than budget must return None, got {info:?}"
        );
        assert_eq!(classified.len(), 2, "slice should be unchanged");
    }

    #[test]
    fn changed_test_inventory_recomputes_only_directly_called_owner_seams() -> Result<(), String> {
        let root = make_tempdir("targeted-test-owner-selection")?;
        write_file(
            &root.join("Cargo.toml"),
            "[package]\nname = \"pricing_fixture\"\nversion = \"0.1.0\"\nedition = \"2024\"\n",
        )?;
        write_file(
            &root.join("src/lib.rs"),
            r#"
pub fn discounted_total(amount: i32) -> i32 { if amount >= 100 { amount - 10 } else { amount } }
pub fn unrelated_total(amount: i32) -> i32 { if amount >= 50 { amount - 5 } else { amount } }
"#,
        )?;
        write_file(
            &root.join("tests/pricing.rs"),
            r#"
use pricing_fixture::{discounted_total};
#[test]
fn discounted_total_case() {
    assert_eq!(discounted_total(100), 90);
}
"#,
        )?;

        let inventory = inventory_changed_test_classified_seams_at_with_config_node(
            &root,
            &RiprConfig::default(),
            Path::new("tests/pricing.rs"),
            None,
        )?;
        if inventory.selected_test_count != 1 {
            return Err(format!(
                "expected one selected test, got {}",
                inventory.selected_test_count
            ));
        }
        if inventory.direct_call_names != ["discounted_total".to_string()] {
            return Err(format!(
                "unexpected owner-call selection: {:?}",
                inventory.direct_call_names
            ));
        }
        if inventory.classified.is_empty() {
            return Err("expected directly called owner seams".to_string());
        }
        if inventory
            .classified
            .iter()
            .any(|entry| entry.seam.owner().ends_with("::unrelated_total"))
        {
            return Err("unrelated owner seams must not be recomputed".to_string());
        }
        if inventory.file_fact_cache.misses == 0 {
            return Err("cold targeted run should record file-fact misses".to_string());
        }

        let warm = inventory_changed_test_classified_seams_at_with_config_node(
            &root,
            &RiprConfig::default(),
            Path::new("tests/pricing.rs"),
            None,
        )?;
        if warm.file_fact_cache.hits == 0 || warm.file_fact_cache.misses != 0 {
            return Err(format!(
                "warm targeted run should reuse all file facts, got {:?}",
                warm.file_fact_cache
            ));
        }
        let _ = std::fs::remove_dir_all(&root);
        Ok(())
    }

    #[test]
    fn changed_test_inventory_selects_one_test_node_within_a_file() -> Result<(), String> {
        let root = make_tempdir("targeted-test-node-selection")?;
        write_file(
            &root.join("Cargo.toml"),
            "[package]\nname = \"pricing_fixture\"\nversion = \"0.1.0\"\nedition = \"2024\"\n",
        )?;
        write_file(
            &root.join("src/lib.rs"),
            r#"
pub fn discounted_total(amount: i32) -> i32 { if amount >= 100 { amount - 10 } else { amount } }
pub fn surcharge_total(amount: i32) -> i32 { if amount >= 50 { amount + 5 } else { amount } }
"#,
        )?;
        write_file(
            &root.join("tests/pricing.rs"),
            r#"
use pricing_fixture::{discounted_total, surcharge_total};
#[test]
fn discounted_total_case() { assert_eq!(discounted_total(100), 90); }
#[test]
fn surcharge_total_case() { assert_eq!(surcharge_total(50), 55); }
"#,
        )?;

        let inventory = inventory_changed_test_classified_seams_at_with_config_node(
            &root,
            &RiprConfig::default(),
            Path::new("tests/pricing.rs"),
            Some("discounted_total_case"),
        )?;
        if inventory.selected_test_count != 1
            || inventory.direct_call_names != ["discounted_total".to_string()]
            || inventory
                .classified
                .iter()
                .any(|entry| entry.seam.owner().ends_with("::surcharge_total"))
        {
            return Err(format!(
                "test-node selector did not isolate the requested test: count={} calls={:?}",
                inventory.selected_test_count, inventory.direct_call_names
            ));
        }
        let _ = std::fs::remove_dir_all(&root);
        Ok(())
    }

    #[test]
    fn changed_test_inventory_rejects_unknown_test_node() -> Result<(), String> {
        let root = make_tempdir("targeted-test-node-missing")?;
        write_file(
            &root.join("src/lib.rs"),
            "pub fn discounted_total(amount: i32) -> i32 { amount }",
        )?;
        write_file(
            &root.join("tests/pricing.rs"),
            "#[test] fn discounted_total_case() { assert_eq!(discounted_total(1), 1); }",
        )?;
        let result = inventory_changed_test_classified_seams_at_with_config_node(
            &root,
            &RiprConfig::default(),
            Path::new("tests/pricing.rs"),
            Some("missing_case"),
        );
        let _ = std::fs::remove_dir_all(&root);
        match result {
            Err(TargetedTestInventoryError::Selector {
                kind: CHANGED_TEST_UNRESOLVED,
                message,
                ..
            }) if message.contains("::missing_case") => Ok(()),
            Err(TargetedTestInventoryError::Selector { kind, message, .. }) => Err(format!(
                "unexpected missing-node limitation {kind}: {message}"
            )),
            Err(TargetedTestInventoryError::Analysis(message)) => {
                Err(format!("unexpected missing-node diagnostic: {message}"))
            }
            Ok(_) => Err("unknown test node must fail closed".to_string()),
        }
    }

    #[test]
    fn changed_test_inventory_refuses_ambiguous_direct_production_owner() -> Result<(), String> {
        let root = make_tempdir("targeted-test-ambiguous-owner")?;
        write_file(
            &root.join("src/first.rs"),
            "pub fn same_name(amount: i32) -> i32 { if amount > 0 { amount } else { 0 } }",
        )?;
        write_file(
            &root.join("src/second.rs"),
            "pub fn same_name(amount: i32) -> i32 { if amount >= 0 { amount } else { 0 } }",
        )?;
        write_file(
            &root.join("tests/pricing.rs"),
            "#[test] fn same_name_case() { assert_eq!(same_name(1), 1); }",
        )?;

        let result = inventory_changed_test_classified_seams_at_with_config_node(
            &root,
            &RiprConfig::default(),
            Path::new("tests/pricing.rs"),
            None,
        );
        let _ = std::fs::remove_dir_all(&root);
        match result {
            Err(TargetedTestInventoryError::Selector {
                kind: CHANGED_TEST_OWNER_AMBIGUOUS,
                message,
                selected_test_count: 1,
                ..
            }) if message.contains("ambiguous direct production owner `same_name`") => Ok(()),
            Err(TargetedTestInventoryError::Selector { kind, message, .. }) => {
                Err(format!("unexpected ambiguity limitation {kind}: {message}"))
            }
            Err(TargetedTestInventoryError::Analysis(message)) => {
                Err(format!("unexpected ambiguity diagnostic: {message}"))
            }
            Ok(_) => Err("ambiguous direct owner must fail closed".to_string()),
        }
    }

    #[test]
    fn changed_test_inventory_excludes_foreign_constructor_collision() -> Result<(), String> {
        let root = make_tempdir("targeted-foreign-constructor")?;
        write_file(
            &root.join("src/lib.rs"),
            r#"
pub struct Plan { pub published_payload_bytes: usize, pub suppressed_payload_bytes: usize }
pub fn diagnostic_refresh_plan() -> Plan {
    Plan { published_payload_bytes: 1, suppressed_payload_bytes: 0 }
}
pub struct Alpha;
impl Alpha { pub fn new() -> Self { Self } }
pub struct Beta;
impl Beta { pub fn new() -> Self { Self } }
use std::collections::BTreeMap;
#[test] fn selected() {
    let previous = BTreeMap::<usize, usize>::new();
    let plan = diagnostic_refresh_plan();
    assert!(plan.published_payload_bytes > 0);
    assert!(previous.is_empty());
}
"#,
        )?;
        let inventory = inventory_changed_test_classified_seams_at_with_config_node(
            &root,
            &RiprConfig::default(),
            Path::new("src/lib.rs"),
            Some("selected"),
        )?;
        let owners = inventory
            .classified
            .iter()
            .map(|entry| entry.seam.owner())
            .collect::<BTreeSet<_>>();
        if inventory.selected_test_count != 1
            || inventory.direct_call_names != ["diagnostic_refresh_plan"]
            || owners != BTreeSet::from(["src/lib.rs::diagnostic_refresh_plan"])
            || !inventory
                .classified
                .iter()
                .any(|entry| entry.seam.expression().contains("published_payload_bytes"))
            || !inventory
                .classified
                .iter()
                .any(|entry| entry.seam.expression().contains("suppressed_payload_bytes"))
        {
            return Err(format!(
                "foreign constructor changed exact owner selection: {owners:?}"
            ));
        }
        std::fs::remove_dir_all(root).map_err(|error| error.to_string())
    }

    fn composed_grouped_import_fixture(callable_static: bool) -> Result<PathBuf, String> {
        let root = make_tempdir("targeted-composed-grouped-import")?;
        write_file(
            &root.join("Cargo.toml"),
            "[package]\nname = \"selected_binding\"\nversion = \"0.1.0\"\nedition = \"2024\"\n",
        )?;
        write_file(&root.join("src/lib.rs"), "mod lsp;\n")?;
        write_file(
            &root.join("src/lsp.rs"),
            "mod diagnostics;\n#[cfg(test)]\nmod tests;\n#[cfg(test)]\nmod support;\n",
        )?;
        write_file(
            &root.join("src/lsp/diagnostics.rs"),
            r#"
pub struct Plan { pub published_payload_bytes: usize, pub suppressed_payload_bytes: usize }
pub fn diagnostic_refresh_plan() -> Plan {
    Plan { published_payload_bytes: 1, suppressed_payload_bytes: 0 }
}
"#,
        )?;
        write_file(
            &root.join("src/lsp/support.rs"),
            "pub static diagnostic_refresh_plan: fn() -> super::diagnostics::Plan = || super::diagnostics::Plan { published_payload_bytes: 9, suppressed_payload_bytes: 9 };\n",
        )?;
        let module = if callable_static {
            "support"
        } else {
            "diagnostics"
        };
        write_file(
            &root.join("src/lsp/tests.rs"),
            &format!(
                r#"
use super::{module}::{{diagnostic_refresh_plan}};
#[test] fn selected() {{
    let plan = diagnostic_refresh_plan();
    assert!(plan.published_payload_bytes > 0);
}}
"#
            ),
        )?;
        let files = [
            "src/lib.rs",
            "src/lsp.rs",
            "src/lsp/diagnostics.rs",
            "src/lsp/tests.rs",
            "src/lsp/support.rs",
        ]
        .map(|path| root.join(path));
        let index = crate::analysis::facts::build_index(&root, &files)?;
        assert!(
            index
                .functions()
                .iter()
                .any(|function| function.name == "diagnostic_refresh_plan"
                    && !function.source_role.is_evidence_role())
        );
        assert!(
            index
                .tests()
                .iter()
                .any(|test| test.name == "selected" && test.file == root.join("src/lsp/tests.rs"))
        );
        assert!(
            index
                .files()
                .get(&root.join("src/lsp/tests.rs"))
                .is_some_and(|facts| !facts.used_lexical_fallback)
        );
        Ok(root)
    }

    #[test]
    fn changed_test_inventory_composed_grouped_import_reaches_exact_owner() -> Result<(), String> {
        let root = composed_grouped_import_fixture(false)?;
        let inventory = inventory_changed_test_classified_seams_at_with_config_node(
            &root,
            &RiprConfig::default(),
            Path::new("src/lsp/tests.rs"),
            Some("selected"),
        )?;
        assert_eq!(inventory.selected_test_count, 1);
        assert_eq!(inventory.direct_call_names, ["diagnostic_refresh_plan"]);
        assert!(!inventory.classified.is_empty());
        assert!(
            inventory.classified.iter().all(
                |entry| entry.seam.owner() == "src/lsp/diagnostics.rs::diagnostic_refresh_plan"
            )
        );
        for field in ["published_payload_bytes", "suppressed_payload_bytes"] {
            assert!(
                inventory
                    .classified
                    .iter()
                    .any(|entry| entry.seam.expression().contains(field)),
                "missing {field}"
            );
        }
        std::fs::remove_dir_all(root).map_err(|error| error.to_string())
    }

    #[test]
    fn changed_test_inventory_composed_callable_static_refuses_owner() -> Result<(), String> {
        let root = composed_grouped_import_fixture(true)?;
        let result = inventory_changed_test_classified_seams_at_with_config_node(
            &root,
            &RiprConfig::default(),
            Path::new("src/lsp/tests.rs"),
            Some("selected"),
        );
        std::fs::remove_dir_all(root).map_err(|error| error.to_string())?;
        assert!(
            matches!(
                result,
                Err(TargetedTestInventoryError::Selector {
                    kind: CHANGED_TEST_OWNER_UNRESOLVED,
                    selected_test_count: 1,
                    ..
                })
            ),
            "callable static must select no production seams: {result:?}"
        );
        Ok(())
    }

    #[test]
    fn changed_test_inventory_exact_occurrence_multiline_constructor() -> Result<(), String> {
        let root = make_tempdir("targeted-exact-multiline")?;
        write_file(
            &root.join("Cargo.toml"),
            "[package]\nname = \"occurrence\"\nversion = \"0.1.0\"\nedition = \"2024\"\n",
        )?;
        write_file(
            &root.join("src/lib.rs"),
            r#"
pub struct Alpha;
impl Alpha { pub fn new(x: i32) -> i32 { if x > 0 { x } else { 0 } } }
#[test] fn selected() {
    assert_eq!(crate::Alpha::
        new(1), 1);
}
"#,
        )?;
        let file = root.join("src/lib.rs");
        let index = crate::analysis::facts::build_index(&root, std::slice::from_ref(&file))?;
        assert!(
            !index
                .files()
                .get(&file)
                .ok_or("missing indexed file")?
                .used_lexical_fallback
        );
        assert_eq!(index.tests().len(), 1);
        assert!(index.functions().iter().any(|function| function.name == "new"
            && matches!(&function.impl_context, crate::analysis::facts::FunctionImplContext::Impl { self_type } if self_type == "Alpha")
            && !function.source_role.is_evidence_role()));
        let inventory = inventory_changed_test_classified_seams_at_with_config_node(
            &root,
            &RiprConfig::default(),
            Path::new("src/lib.rs"),
            Some("selected"),
        )?;
        assert_eq!(inventory.selected_test_count, 1);
        assert_eq!(inventory.direct_call_names, ["new"]);
        assert!(!inventory.classified.is_empty());
        assert!(
            inventory
                .classified
                .iter()
                .all(|entry| entry.seam.owner() == "src/lib.rs::impl Alpha::new")
        );
        std::fs::remove_dir_all(root).map_err(|error| error.to_string())
    }

    #[test]
    fn changed_test_inventory_exact_occurrence_parameter_inputs_preserved() -> Result<(), String> {
        // Real rstest dependency/layout; the separate CLI qualification also compiles
        // and executes these inputs with invocation counters. Index capture alone is
        // not a claim that an arbitrary proc-macro harness executes its input.
        for (label, input, body, expected) in [
            (
                "qualified",
                "#[values(crate::owner(1))] x: i32",
                "assert_eq!(x, 1);",
                Some("src/lib.rs::owner"),
            ),
            (
                "inherent",
                "#[values(Alpha::new(1))] x: i32",
                "assert_eq!(x, 1);",
                Some("src/lib.rs::impl Alpha::new"),
            ),
            (
                "multiline",
                "#[values(crate::\nowner(1), crate::owner(2))] x: i32",
                "assert!(x > 0);",
                Some("src/lib.rs::owner"),
            ),
            (
                "bare",
                "#[values(owner(1))] x: i32",
                "assert_eq!(x, 1);",
                None,
            ),
            (
                "mixed",
                "#[values(crate::owner(1), foreign::owner(2))] x: i32",
                "assert!(x > 0);",
                None,
            ),
            (
                "reverse",
                "#[values(foreign::owner(2), crate::owner(1))] x: i32",
                "assert!(x > 0);",
                None,
            ),
            (
                "nested",
                "#[values(crate::owner(1), opaque!(crate::owner(2)))] x: i32",
                "assert!(x > 0);",
                None,
            ),
            (
                "dormant",
                "#[values({ fn dormant() { crate::owner(2); } crate::owner(1) })] x: i32",
                "assert!(x > 0);",
                None,
            ),
            (
                "closure-parameter",
                "",
                "crate::owner(1); let _ = |#[values(crate::owner(2))] x: i32| x;",
                None,
            ),
            (
                "closure-parameter-reverse",
                "",
                "let _ = |#[values(crate::owner(2))] x: i32| x; crate::owner(1);",
                None,
            ),
            (
                "body-free",
                "",
                "assert_eq!(crate::owner(1), 1);",
                Some("src/lib.rs::owner"),
            ),
            (
                "body-inherent",
                "",
                "assert_eq!(Alpha::new(1), 1);",
                Some("src/lib.rs::impl Alpha::new"),
            ),
        ] {
            let root = make_tempdir(&format!("targeted-parameter-{label}"))?;
            write_file(
                &root.join("Cargo.toml"),
                "[package]\nname = \"occurrence\"\nversion = \"0.1.0\"\nedition = \"2024\"\n[dev-dependencies]\nrstest = { version = \"=0.27.0\", default-features = false }\n",
            )?;
            let attribute = if input.is_empty() {
                "#[test]"
            } else {
                "#[rstest]"
            };
            write_file(
                &root.join("src/lib.rs"),
                &format!(
                    r#"
pub fn owner(x: i32) -> i32 {{ if x > 0 {{ x }} else {{ 0 }} }}
pub struct Alpha;
impl Alpha {{ pub fn new(x: i32) -> i32 {{ if x > 0 {{ x }} else {{ 0 }} }} }}
#[cfg(test)] use rstest::rstest;
#[cfg(test)] {attribute}
fn selected({input}) {{ {body} }}
"#
                ),
            )?;
            let file = root.join("src/lib.rs");
            let index = crate::analysis::facts::build_index(&root, std::slice::from_ref(&file))?;
            assert!(
                !index
                    .files()
                    .get(&file)
                    .ok_or("missing indexed input")?
                    .used_lexical_fallback,
                "{label}: refusal must not be earned through parser fallback"
            );
            assert_eq!(
                index.tests().len(),
                1,
                "{label}: selected test must be captured"
            );
            let result = inventory_changed_test_classified_seams_at_with_config_node(
                &root,
                &RiprConfig::default(),
                Path::new("src/lib.rs"),
                Some("selected"),
            );
            if let Some(owner) = expected {
                let inventory = result.map_err(|error| format!("{label}: {error:?}"))?;
                assert_eq!(inventory.selected_test_count, 1, "{label}");
                assert!(!inventory.classified.is_empty(), "{label}");
                assert!(
                    inventory
                        .classified
                        .iter()
                        .all(|entry| entry.seam.owner() == owner),
                    "{label}"
                );
            } else {
                assert!(
                    matches!(
                        result,
                        Err(TargetedTestInventoryError::Selector {
                            kind: CHANGED_TEST_OWNER_UNRESOLVED,
                            selected_test_count: 1,
                            ..
                        })
                    ),
                    "{label}: {result:?}"
                );
            }
            std::fs::remove_dir_all(root).map_err(|error| error.to_string())?;
        }
        Ok(())
    }

    #[test]
    fn changed_test_inventory_exact_occurrence_terminal_type_arguments() -> Result<(), String> {
        let free = "pub fn owner<T>(x: i32) -> i32 { if x > 0 { x } else { 0 } }";
        let inherent = "pub struct Alpha; impl Alpha { pub fn new<T>(x: i32) -> i32 { if x > 0 { x } else { 0 } } }";
        let qualifier = "pub struct Alpha<T>(std::marker::PhantomData<T>); impl<T> Alpha<T> { pub fn new(x: i32) -> i32 { if x > 0 { x } else { 0 } } }";
        for (label, declaration, setup, body, expected) in [
            (
                "bare",
                free,
                "",
                "assert_eq!(owner::<u8>(1), 1);",
                Some("src/lib.rs::owner"),
            ),
            (
                "qualified",
                free,
                "",
                "assert_eq!(crate::owner::<u8>(1), 1);",
                Some("src/lib.rs::owner"),
            ),
            (
                "multiline",
                free,
                "",
                "assert_eq!(crate::\nowner::<u8>(1), 1);",
                Some("src/lib.rs::owner"),
            ),
            (
                "body",
                free,
                "",
                "crate::owner::<u8>(1);",
                Some("src/lib.rs::owner"),
            ),
            (
                "inherent",
                inherent,
                "",
                "assert_eq!(Alpha::new::<u8>(1), 1);",
                Some("src/lib.rs::impl Alpha::new"),
            ),
            (
                "generic-qualifier",
                qualifier,
                "",
                "assert_eq!(Alpha::<u8>::new(1), 1);",
                None,
            ),
            (
                "mixed",
                free,
                "",
                "crate::owner::<u8>(1); foreign::owner::<u8>(2);",
                None,
            ),
            (
                "reverse",
                free,
                "",
                "foreign::owner::<u8>(2); crate::owner::<u8>(1);",
                None,
            ),
            (
                "raw",
                free,
                "",
                "assert_eq!(crate::r#owner::<u8>(1), 1);",
                None,
            ),
            ("receiver", inherent, "", "Alpha.new::<u8>(1);", None),
            (
                "opaque",
                free,
                "macro_rules! assert_eq { ($($t:tt)*) => { core::hint::black_box(()); }; }",
                "assert_eq!(crate::owner::<u8>(1), 1);",
                None,
            ),
        ] {
            let root = make_tempdir(&format!("targeted-terminal-args-{label}"))?;
            write_file(
                &root.join("Cargo.toml"),
                "[package]\nname = \"occurrence\"\nversion = \"0.1.0\"\nedition = \"2024\"\n",
            )?;
            write_file(
                &root.join("src/lib.rs"),
                &format!("{declaration}\n{setup}\n#[test] fn selected() {{ {body} }}\n"),
            )?;
            let file = root.join("src/lib.rs");
            let index = crate::analysis::facts::build_index(&root, std::slice::from_ref(&file))?;
            assert!(
                !index
                    .files()
                    .get(&file)
                    .ok_or("missing source")?
                    .used_lexical_fallback,
                "{label}"
            );
            assert_eq!(index.tests().len(), 1, "{label}");
            let target = if declaration == free { "owner" } else { "new" };
            assert!(
                index.tests()[0]
                    .calls
                    .iter()
                    .any(|call| call.name == target),
                "{label}: target call must be captured"
            );
            assert!(
                index
                    .functions()
                    .iter()
                    .any(|function| function.name == target
                        && !function.source_role.is_evidence_role()),
                "{label}: production target must be indexed"
            );
            let result = inventory_changed_test_classified_seams_at_with_config_node(
                &root,
                &RiprConfig::default(),
                Path::new("src/lib.rs"),
                Some("selected"),
            );
            if let Some(owner) = expected {
                let inventory = result.map_err(|error| format!("{label}: {error:?}"))?;
                assert_eq!(inventory.selected_test_count, 1, "{label}");
                assert!(!inventory.classified.is_empty(), "{label}");
                assert!(
                    inventory
                        .classified
                        .iter()
                        .all(|entry| entry.seam.owner() == owner),
                    "{label}"
                );
                let source = &index.files().get(&file).ok_or("missing source")?.source;
                let occurrences = super::super::classify::TargetedCallSyntax::new(&index)
                    .occurrences(&index.tests()[0], true, |_, _| true);
                assert!(!occurrences.is_empty(), "{label}");
                for call in occurrences {
                    assert_eq!(
                        &source[call.range.clone().ok_or("unmapped terminal call")?],
                        call.text,
                        "{label}"
                    );
                    assert!(call.text.contains("::<u8>"), "{label}: {call:?}");
                }
            } else {
                assert!(
                    matches!(
                        result,
                        Err(TargetedTestInventoryError::Selector {
                            kind: CHANGED_TEST_OWNER_UNRESOLVED,
                            selected_test_count: 1,
                            ..
                        })
                    ),
                    "{label}: {result:?}"
                );
            }
            std::fs::remove_dir_all(root).map_err(|error| error.to_string())?;
        }
        Ok(())
    }

    #[test]
    fn changed_test_inventory_exact_occurrence_trailing_comments() -> Result<(), String> {
        for (label, input, body, expected) in [
            (
                "block",
                "",
                "assert_eq!(crate::owner(1), 1, /* π */);",
                true,
            ),
            ("line", "", "assert_eq!(crate::owner(1), 1, // π\n);", true),
            ("single", "", "assert!(crate::owner(1) > 0, /* π */);", true),
            (
                "no-comma",
                "",
                "assert_eq!(crate::owner(1), 1 /* , */);",
                true,
            ),
            (
                "nested",
                "",
                "assert_eq!(crate::owner(1), { let _ = (1,); 1 } /* , */);",
                true,
            ),
            (
                "nested-comma",
                "",
                "assert_eq!(crate::owner(1), (1), /* π */);",
                true,
            ),
            (
                "values-block",
                "#[values(crate::owner(1), /* π */)] x: i32",
                "assert_eq!(x, 1);",
                true,
            ),
            (
                "values-line",
                "#[values(crate::owner(1), // π\n)] x: i32",
                "assert_eq!(x, 1);",
                true,
            ),
            (
                "mixed",
                "",
                "assert_eq!(crate::owner(1), 1, /* π */); foreign::owner(2);",
                false,
            ),
            (
                "reverse",
                "",
                "foreign::owner(2); assert_eq!(crate::owner(1), 1, /* π */);",
                false,
            ),
            (
                "diagnostic",
                "",
                "assert_eq!(crate::owner(1), 1, \"{}\", crate::owner(2), /* π */);",
                false,
            ),
            (
                "values-opaque",
                "#[values(opaque!(crate::owner(1)), /* π */)] x: i32",
                "assert_eq!(x, 1);",
                false,
            ),
        ] {
            let root = make_tempdir(&format!("targeted-trailing-comments-{label}"))?;
            write_file(
                &root.join("Cargo.toml"),
                "[package]\nname = \"occurrence\"\nversion = \"0.1.0\"\nedition = \"2024\"\n[dev-dependencies]\nrstest = { version = \"=0.27.0\", default-features = false }\n",
            )?;
            let attribute = if input.is_empty() {
                "#[test]"
            } else {
                "#[rstest]"
            };
            write_file(
                &root.join("src/lib.rs"),
                &format!(
                    "pub fn owner(x: i32) -> i32 {{ if x > 0 {{ x }} else {{ 0 }} }}\n#[cfg(test)] use rstest::rstest;\n#[cfg(test)] {attribute}\nfn selected({input}) {{ {body} }}\n"
                ),
            )?;
            let file = root.join("src/lib.rs");
            let index = crate::analysis::facts::build_index(&root, std::slice::from_ref(&file))?;
            assert!(
                !index
                    .files()
                    .get(&file)
                    .ok_or("missing source")?
                    .used_lexical_fallback,
                "{label}"
            );
            assert_eq!(index.tests().len(), 1, "{label}");
            assert!(
                index.tests()[0]
                    .calls
                    .iter()
                    .any(|call| call.name == "owner"),
                "{label}: target call must be captured"
            );
            assert!(
                index
                    .functions()
                    .iter()
                    .any(|function| function.name == "owner"
                        && !function.source_role.is_evidence_role()),
                "{label}: production target must be indexed"
            );
            let result = inventory_changed_test_classified_seams_at_with_config_node(
                &root,
                &RiprConfig::default(),
                Path::new("src/lib.rs"),
                Some("selected"),
            );
            if expected {
                let inventory = result.map_err(|error| format!("{label}: {error:?}"))?;
                assert_eq!(inventory.selected_test_count, 1, "{label}");
                assert!(!inventory.classified.is_empty(), "{label}");
                assert!(
                    inventory
                        .classified
                        .iter()
                        .all(|entry| entry.seam.owner() == "src/lib.rs::owner"),
                    "{label}"
                );
                let source = &index.files().get(&file).ok_or("missing source")?.source;
                let occurrences = super::super::classify::TargetedCallSyntax::new(&index)
                    .occurrences(&index.tests()[0], true, |_, _| true);
                let owners = occurrences
                    .iter()
                    .filter(|call| call.name == "owner")
                    .collect::<Vec<_>>();
                assert_eq!(owners.len(), 1, "{label}: {occurrences:?}");
                let call = owners[0];
                assert_eq!(
                    &source[call.range.clone().ok_or("unmapped commented operand")?],
                    "crate::owner(1)",
                    "{label}"
                );
                assert_eq!(call.text, "crate::owner(1)", "{label}");
            } else {
                assert!(
                    matches!(
                        result,
                        Err(TargetedTestInventoryError::Selector {
                            kind: CHANGED_TEST_OWNER_UNRESOLVED,
                            selected_test_count: 1,
                            ..
                        })
                    ),
                    "{label}: {result:?}"
                );
            }
            std::fs::remove_dir_all(root).map_err(|error| error.to_string())?;
        }
        Ok(())
    }

    #[test]
    fn changed_test_inventory_exact_occurrence_parameter_offsets() -> Result<(), String> {
        let root = make_tempdir("targeted-parameter-offsets")?;
        write_file(
            &root.join("Cargo.toml"),
            "[package]\nname = \"occurrence\"\nversion = \"0.1.0\"\nedition = \"2024\"\n",
        )?;
        write_file(
            &root.join("src/lib.rs"),
            r#"
pub fn owner(x: i32) -> i32 { if x > 0 { x } else { 0 } }
#[rstest]
fn selected(#[values(/* π */ crate::owner(1), crate::owner(2), crate::
owner(3))] x: i32) { assert!(x > 0); }
"#,
        )?;
        let file = root.join("src/lib.rs");
        let index = crate::analysis::facts::build_index(&root, std::slice::from_ref(&file))?;
        let test = index
            .tests()
            .iter()
            .find(|test| test.name == "selected")
            .ok_or("missing test")?;
        let calls = super::super::classify::TargetedCallSyntax::new(&index).occurrences(
            test,
            true,
            |_, _| true,
        );
        let owners = calls
            .iter()
            .filter(|call| call.name == "owner")
            .collect::<Vec<_>>();
        assert_eq!(owners.len(), 3, "{calls:?}");
        assert_eq!(owners[0].text, "crate::owner(1)");
        assert_eq!(owners[1].text, "crate::owner(2)");
        assert_eq!(owners[2].text, "crate::\nowner(3)");
        assert_ne!(owners[0].range, owners[1].range);
        let source = &index.files().get(&file).ok_or("missing source")?.source;
        for call in owners {
            assert_eq!(
                &source[call.range.clone().ok_or("unmapped input")?],
                call.text
            );
            assert!(matches!(
                call.shape,
                super::super::classify::TargetedCallShape::Path { .. }
            ));
        }
        std::fs::remove_dir_all(root).map_err(|error| error.to_string())
    }

    #[test]
    fn changed_test_inventory_exact_occurrence_rows_preserve_offsets() -> Result<(), String> {
        let root = make_tempdir("targeted-occurrence-offsets")?;
        write_file(
            &root.join("Cargo.toml"),
            "[package]\nname = \"occurrence\"\nversion = \"0.1.0\"\nedition = \"2024\"\n",
        )?;
        write_file(
            &root.join("src/lib.rs"),
            r#"
pub struct Alpha;
impl Alpha { pub fn new(x: i32) -> i32 { if x > 0 { x } else { 0 } } }
#[test]
fn selected() {
    let _label = "π"; assert_eq!(crate::Alpha::new(1), crate::Alpha::new(2));
    assert!(crate::Alpha::
        new(3) > 0,);
    let left = Alpha::new(4); left.field.is_empty(); right.field.is_empty();
}
"#,
        )?;
        let file = root.join("src/lib.rs");
        let index = crate::analysis::facts::build_index(&root, std::slice::from_ref(&file))?;
        let test = index
            .tests()
            .iter()
            .find(|test| test.name == "selected")
            .ok_or("missing indexed test")?;
        assert!(
            !index
                .files()
                .get(&file)
                .ok_or("missing indexed file")?
                .used_lexical_fallback
        );
        let syntax = super::super::classify::OwnerPinSyntax::default();
        let calls = super::super::classify::TargetedCallSyntax::new(&index).occurrences(
            test,
            syntax.targeted_source_provenance_is_admitted(test, &index),
            |line, name| syntax.targeted_macro_binding_is_unambiguous(test, line, name, &index),
        );
        let new = calls
            .iter()
            .filter(|call| call.name == "new")
            .collect::<Vec<_>>();
        assert_eq!(new.len(), 4, "{calls:?}");
        assert!(new.iter().all(|call| call.range.is_some()));
        assert_eq!(new[0].text, "crate::Alpha::new(1)");
        assert_eq!(new[1].text, "crate::Alpha::new(2)");
        assert_ne!(new[0].range, new[1].range);
        assert_eq!(new[2].text, "crate::Alpha::\n        new(3)");
        let methods = calls
            .iter()
            .filter(|call| call.name == "is_empty")
            .collect::<Vec<_>>();
        assert_eq!(methods.len(), 2, "{calls:?}");
        assert_ne!(methods[0].range, methods[1].range);
        assert!(methods.iter().all(|call| matches!(
            call.shape,
            super::super::classify::TargetedCallShape::Unsupported
        )));
        for call in &calls {
            let range = call.range.clone().ok_or("unexpected unproven row")?;
            assert_eq!(
                &index
                    .files()
                    .get(&file)
                    .ok_or("missing indexed file")?
                    .source[range],
                call.text
            );
        }
        std::fs::remove_dir_all(root).map_err(|error| error.to_string())
    }

    #[test]
    fn changed_test_inventory_exact_occurrence_opaque_and_mixed_refusals() -> Result<(), String> {
        for (label, setup, body) in [
            ("mixed", "", "Alpha::new(1); foreign::Alpha::new(2);"),
            ("reverse", "", "foreign::Alpha::new(2); Alpha::new(1);"),
            ("opaque", "", "Alpha::new(1); opaque!(Alpha::new(2));"),
            (
                "opaque-reverse",
                "",
                "opaque!(Alpha::new(2)); Alpha::new(1);",
            ),
            (
                "nested-opaque",
                "",
                "assert_eq!(Alpha::new(1), opaque!(Alpha::new(2)));",
            ),
            (
                "format",
                "",
                "assert_eq!(Alpha::new(1), 1, \"{}\", Alpha::new(2));",
            ),
            (
                "custom-assert",
                "macro_rules! assert_eq { ($($t:tt)*) => { core::hint::black_box(()); } }",
                "assert_eq!(Alpha::new(1), 1);",
            ),
            (
                "imported-assert",
                "use foreign::verify as assert_eq;",
                "assert_eq!(Alpha::new(1), 1);",
            ),
            (
                "operand-dormant",
                "",
                "assert_eq!({ fn dormant() { foreign::Alpha::new(1); } Alpha::new(2) }, 2);",
            ),
            ("malformed-arity", "", "assert_eq!(Alpha::new(1));"),
            (
                "dormant",
                "",
                "fn dormant() { foreign::Alpha::new(1); } Alpha::new(2);",
            ),
            (
                "template",
                "",
                "macro_rules! dormant { () => { foreign::Alpha::new(1) }; } Alpha::new(2);",
            ),
            (
                "multiline",
                "",
                "Alpha::new(1); foreign:: /* trivia */\n Alpha::new(2);",
            ),
            ("receiver-mixed", "", "Alpha::new(1); unknown.new();"),
            ("receiver-reverse", "", "unknown.new(); Alpha::new(1);"),
        ] {
            let root = make_tempdir(&format!("targeted-occurrence-{label}"))?;
            write_file(
                &root.join("Cargo.toml"),
                "[package]\nname = \"occurrence\"\nversion = \"0.1.0\"\nedition = \"2024\"\n",
            )?;
            write_file(
                &root.join("src/lib.rs"),
                &format!(
                    "pub struct Alpha;\nimpl Alpha {{ pub fn new(x: i32) -> i32 {{ if x > 0 {{ x }} else {{ 0 }} }} }}\n{setup}\n#[test]\nfn selected() {{ {body} }}\n"
                ),
            )?;
            let file = root.join("src/lib.rs");
            let index = crate::analysis::facts::build_index(&root, std::slice::from_ref(&file))?;
            assert_eq!(index.tests().len(), 1, "{label}: setup missing test");
            assert!(
                index.tests()[0].calls.iter().any(|call| call.name == "new"),
                "{label}: missing captured call"
            );
            assert!(
                !index
                    .files()
                    .get(&file)
                    .ok_or("missing indexed file")?
                    .used_lexical_fallback,
                "{label}: parser fallback"
            );
            let result = inventory_changed_test_classified_seams_at_with_config_node(
                &root,
                &RiprConfig::default(),
                Path::new("src/lib.rs"),
                Some("selected"),
            );
            std::fs::remove_dir_all(root).map_err(|error| error.to_string())?;
            assert!(
                matches!(
                    result,
                    Err(TargetedTestInventoryError::Selector {
                        kind: CHANGED_TEST_OWNER_UNRESOLVED,
                        selected_test_count: 1,
                        ..
                    })
                ),
                "{label}: {result:?}"
            );
        }
        Ok(())
    }

    #[test]
    fn changed_test_inventory_exact_occurrence_module_provenance() -> Result<(), String> {
        for (label, declaration, admitted) in [
            ("plain", "mod selected;", true),
            (
                "module-natvis",
                "#[debugger_visualizer(natvis_file=\"visualizer.natvis\")] mod selected;",
                true,
            ),
            (
                "module-gdb",
                "#[debugger_visualizer(gdb_script_file=\"visualizer.py\")] mod selected;",
                true,
            ),
            (
                "module-debug-active",
                "#[cfg_attr(test,debugger_visualizer(natvis_file=\"visualizer.natvis\"))] mod selected;",
                true,
            ),
            (
                "module-debug-computed",
                "#[debugger_visualizer(natvis_file=concat!(\"visualizer.natvis\"))] mod selected;",
                false,
            ),
            (
                "module-debug-disabled",
                "#[debugger_visualizer(natvis_file=\"visualizer.natvis\")] #[cfg(any())] mod selected;",
                false,
            ),
            ("test-cfg", "#[cfg(test)] mod selected;", true),
            ("false-cfg", "#[cfg(any())] mod selected;", false),
            ("lint", "#[allow(dead_code)] mod selected;", true),
            (
                "inert-cfg-attr",
                "#[cfg_attr(test, allow(dead_code))] mod selected;",
                true,
            ),
            (
                "nested-inert-cfg-attr",
                "#[cfg_attr(test, cfg_attr(test, allow(dead_code)))] mod selected;",
                true,
            ),
            (
                "inactive-opaque",
                "#[cfg_attr(not(test), opaque_attr)] mod selected;",
                true,
            ),
            (
                "active-opaque",
                "#[cfg_attr(test, opaque_attr)] mod selected;",
                false,
            ),
            (
                "qualified-lookalike",
                "#[foreign::allow(dead_code)] mod selected;",
                false,
            ),
            ("opaque", "#[opaque_attr] mod selected;", false),
            (
                "nested-active-opaque",
                "#[cfg_attr(test, cfg_attr(test, opaque_attr))] mod selected;",
                false,
            ),
            (
                "nested-inactive-opaque",
                "#[cfg_attr(test, cfg_attr(not(test), opaque_attr))] mod selected;",
                true,
            ),
            (
                "unknown-inert",
                "#[cfg_attr(feature = \"maybe\", allow(dead_code))] mod selected;",
                true,
            ),
            (
                "unknown-opaque",
                "#[cfg_attr(feature = \"maybe\", opaque_attr)] mod selected;",
                false,
            ),
            ("include", "include!(\"selected.rs\");", false),
        ] {
            for (layout, call) in [
                ("line", "crate::owner(1)"),
                ("multiline", "crate::\nowner(1)"),
            ] {
                for shape in ["assertion", "body", "parameter"] {
                    let case = format!("{label}/{layout}/{shape}");
                    let root =
                        make_tempdir(&format!("targeted-provenance-{label}-{layout}-{shape}"))?;
                    write_file(
                        &root.join("Cargo.toml"),
                        "[package]\nname = \"occurrence\"\nversion = \"0.1.0\"\nedition = \"2024\"\n",
                    )?;
                    write_file(
                        &root.join("src/lib.rs"),
                        &format!(
                            "pub fn owner(x: i32) -> i32 {{ if x > 0 {{ x }} else {{ 0 }} }}\n{declaration}\n"
                        ),
                    )?;
                    if shape == "parameter" {
                        write_file(
                            &root.join("Cargo.toml"),
                            "[package]\nname = \"occurrence\"\nversion = \"0.1.0\"\nedition = \"2024\"\n[dev-dependencies]\nrstest = { version = \"=0.27.0\", default-features = false }\n",
                        )?;
                    }
                    if declaration.contains("debugger_visualizer") {
                        write_file(
                            &root.join("src/visualizer.natvis"),
                            "<AutoVisualizer xmlns=\"http://schemas.microsoft.com/vstudio/debugger/natvis/2010\"/>\n",
                        )?;
                        write_file(&root.join("src/visualizer.py"), "# Metadata only.\n")?;
                    }
                    let file = root.join("src/selected.rs");
                    let source = match shape {
                        "body" => format!(
                            "#[test]\nfn selected() {{ let value = {call}; assert_eq!(value, 1); }}\n"
                        ),
                        "parameter" => format!(
                            "#[cfg(test)]\nuse rstest::rstest;\n#[cfg(test)]\n#[rstest]\nfn selected(#[values({call})] x: i32) {{ assert_eq!(x, 1); }}\n"
                        ),
                        _ => format!("#[test]\nfn selected() {{ assert_eq!({call}, 1); }}\n"),
                    };
                    write_file(&file, &source)?;
                    let index = crate::analysis::facts::build_index(
                        &root,
                        &[root.join("src/lib.rs"), file.clone()],
                    )?;
                    assert_eq!(
                        index.tests().len(),
                        1,
                        "{label}/{layout}/{shape}: missing test"
                    );
                    let test = &index.tests()[0];
                    assert_eq!(test.file, file, "{case}: selected source");
                    assert!(
                        test.calls.iter().any(|call| call.name == "owner"),
                        "{case}: missing captured call"
                    );
                    assert!(
                        !index
                            .files()
                            .get(&file)
                            .ok_or("missing indexed file")?
                            .used_lexical_fallback,
                        "{case}: lexical fallback"
                    );
                    assert!(
                        index.functions().iter().any(|owner| owner.name == "owner"),
                        "{case}: missing indexed owner"
                    );
                    let syntax = super::super::classify::OwnerPinSyntax::default();
                    assert_eq!(
                        syntax.targeted_source_provenance_is_admitted(test, &index),
                        admitted,
                        "{label}/{layout}/{shape}: provenance authority",
                    );
                    let result = inventory_changed_test_classified_seams_at_with_config_node(
                        &root,
                        &RiprConfig::default(),
                        Path::new("src/selected.rs"),
                        Some("selected"),
                    );
                    if admitted {
                        let inventory = result
                            .map_err(|error| format!("{label}/{layout}/{shape}: {error:?}"))?;
                        assert!(
                            !inventory.classified.is_empty(),
                            "{label}/{layout}/{shape}: empty owner"
                        );
                        assert!(
                            inventory
                                .classified
                                .iter()
                                .all(|entry| entry.seam.owner() == "src/lib.rs::owner"),
                            "{case}: wrong owner"
                        );
                    } else {
                        assert!(
                            matches!(
                                result,
                                Err(TargetedTestInventoryError::Selector {
                                    kind: CHANGED_TEST_OWNER_UNRESOLVED,
                                    selected_test_count: 1,
                                    ..
                                })
                            ),
                            "{label}/{layout}/{shape}: {result:?}"
                        );
                    }
                    std::fs::remove_dir_all(root).map_err(|error| error.to_string())?;
                }
            }
        }
        Ok(())
    }

    /// Selector/index proof; active feature and no_main rows do not claim
    /// compiler acceptance or libtest invocation. Runtime witnesses are separate.
    #[test]
    fn changed_test_inventory_exact_occurrence_crate_attributes() -> Result<(), String> {
        for (label, attributes, admitted) in [
            ("plain", "", true),
            ("crate-name", "#![crate_name=\"occurrence\"]", true),
            ("crate-name-raw", "#![crate_name=r#\"occurrence\"#]", true),
            (
                "crate-name-escaped",
                "#![crate_name=\"occurr\\u{65}nce\"]",
                true,
            ),
            ("crate-type-lib", "#![crate_type=\"lib\"]", true),
            ("crate-type-rlib", "#![crate_type=\"rlib\"]", true),
            ("crate-type-dylib", "#![crate_type=\"dylib\"]", true),
            ("crate-type-cdylib", "#![crate_type=\"cdylib\"]", true),
            ("crate-type-staticlib", "#![crate_type=\"staticlib\"]", true),
            ("crate-type-bin", "#![crate_type=\"bin\"]", true),
            (
                "crate-type-proc-macro",
                "#![crate_type=\"proc-macro\"]",
                true,
            ),
            ("no-builtins", "#![no_builtins]", true),
            ("active-no-builtins", "#![cfg_attr(test,no_builtins)]", true),
            (
                "unknown-no-builtins",
                "#![cfg_attr(docsrs,no_builtins)]",
                true,
            ),
            ("windows", "#![windows_subsystem=\"windows\"]", true),
            ("console-raw", "#![windows_subsystem=r#\"console\"#]", true),
            (
                "active-windows",
                "#![cfg_attr(test,windows_subsystem=\"windows\")]",
                true,
            ),
            (
                "natvis",
                "#![debugger_visualizer(natvis_file=\"visualizer.natvis\")]",
                true,
            ),
            (
                "gdb",
                "#![debugger_visualizer(gdb_script_file=\"visualizer.py\")]",
                true,
            ),
            ("numeric-name", "#![crate_name=1]", false),
            ("byte-name", "#![crate_name=b\"occurrence\"]", false),
            (
                "computed-name",
                "#![crate_name=concat!(\"occurrence\")]",
                false,
            ),
            ("empty-name", "#![crate_name=\"\"]", false),
            ("invalid-name", "#![crate_name=\"not-a-crate\"]", false),
            ("invalid-type", "#![crate_type=\"unknown\"]", false),
            (
                "invalid-windows",
                "#![windows_subsystem=\"unknown\"]",
                false,
            ),
            (
                "qualified-metadata",
                "#![foreign::crate_type=\"lib\"]",
                false,
            ),
            ("raw-head-metadata", "#![r#crate_type=\"lib\"]", false),
            (
                "natvis-numeric",
                "#![debugger_visualizer(natvis_file=1)]",
                false,
            ),
            (
                "natvis-computed",
                "#![debugger_visualizer(natvis_file=concat!(\"visualizer.natvis\"))]",
                false,
            ),
            (
                "natvis-unknown-key",
                "#![debugger_visualizer(other=\"visualizer.natvis\")]",
                false,
            ),
            (
                "natvis-mixed",
                "#![debugger_visualizer(natvis_file=\"visualizer.natvis\",gdb_script_file=\"visualizer.py\")]",
                false,
            ),
            ("unsafe-symbol", "#![unsafe(no_mangle)]", false),
            (
                "metadata-disabled",
                "#![crate_name=\"occurrence\"]\n#![cfg(any())]",
                false,
            ),
            (
                "metadata-opaque",
                "#![crate_type=\"lib\"]\n#![opaque_attr]",
                false,
            ),
            (
                "crate_name-active",
                "#![cfg_attr(test,crate_name=\"occurrence\")]",
                false,
            ),
            (
                "crate_name-inactive",
                "#![cfg_attr(not(test),crate_name=\"occurrence\")]",
                false,
            ),
            (
                "crate_name-nested-inactive",
                "#![cfg_attr(not(test),cfg_attr(not(test),crate_name=\"occurrence\"))]",
                false,
            ),
            (
                "crate_type-active",
                "#![cfg_attr(test,crate_type=\"lib\")]",
                false,
            ),
            (
                "crate_type-inactive",
                "#![cfg_attr(not(test),crate_type=\"lib\")]",
                false,
            ),
            (
                "crate_type-nested-inactive",
                "#![cfg_attr(not(test),cfg_attr(not(test),crate_type=\"lib\"))]",
                false,
            ),
            ("recursion-limit", "#![recursion_limit = \"256\"]", true),
            ("type-length-limit", "#![type_length_limit = \"256\"]", true),
            ("no-std", "#![no_std]", true),
            ("no-main-source-only", "#![no_main]", true),
            ("feature-source-only", "#![feature(doc_cfg)]", true),
            (
                "active-recursion",
                "#![cfg_attr(test, recursion_limit = \"256\")]",
                true,
            ),
            ("active-no-std", "#![cfg_attr(test, no_std)]", true),
            (
                "unknown-recursion",
                "#![cfg_attr(feature = \"maybe\", recursion_limit = \"256\")]",
                true,
            ),
            (
                "unknown-feature",
                "#![cfg_attr(docsrs, feature(doc_cfg))]",
                true,
            ),
            (
                // Preservation does not bypass the inherited owner-file
                // binding guard for nested cfg_attr payloads (#7082/#7104).
                "nested-feature-owner-refusal",
                "#![cfg_attr(test, cfg_attr(docsrs, feature(doc_cfg)))]",
                false,
            ),
            (
                "inactive-opaque",
                "#![cfg_attr(not(test), opaque_attr)]",
                true,
            ),
            ("false-cfg", "#![cfg(any())]", false),
            ("unknown-cfg", "#![cfg(feature = \"maybe\")]", false),
            ("active-opaque", "#![cfg_attr(test, opaque_attr)]", false),
            ("unknown-opaque", "#![cfg_attr(docsrs, opaque_attr)]", false),
            (
                "qualified-lookalike",
                "#![foreign::recursion_limit = \"256\"]",
                false,
            ),
            (
                "preserving-and-disabled",
                "#![recursion_limit = \"256\"]\n#![cfg(any())]",
                false,
            ),
            (
                "preserving-and-opaque",
                "#![no_std]\n#![opaque_attr]",
                false,
            ),
            (
                "unknown-mixed-exclusion",
                "#![cfg_attr(docsrs, cfg(any()), feature(doc_cfg))]",
                false,
            ),
            ("flag-arguments-source-only", "#![no_std()]", false),
            (
                "limit-computed-source-only",
                "#![recursion_limit = concat!(\"256\")]",
                false,
            ),
            (
                "feature-literal-source-only",
                "#![feature(\"doc_cfg\")]",
                false,
            ),
        ] {
            for layout in ["root", "file-backed", "included"] {
                // Includes stay a separate source-composition refusal, both
                // with and without the newly supported root metadata.
                if layout == "included"
                    && !matches!(
                        label,
                        "plain"
                            | "recursion-limit"
                            | "crate-name"
                            | "crate-type-lib"
                            | "no-builtins"
                            | "windows"
                            | "natvis"
                    )
                {
                    continue;
                }
                for shape in ["assertion", "body", "parameter"] {
                    let case = format!("{label}/{layout}/{shape}");
                    let root = make_tempdir(&format!("targeted-crate-{label}-{layout}-{shape}"))?;
                    write_file(
                        &root.join("Cargo.toml"),
                        "[package]\nname = \"occurrence\"\nversion = \"0.1.0\"\nedition = \"2024\"\n[dev-dependencies]\nrstest = { version = \"=0.27.0\", default-features = false }\n",
                    )?;
                    if attributes.contains("debugger_visualizer") {
                        write_file(
                            &root.join("src/visualizer.natvis"),
                            "<AutoVisualizer xmlns=\"http://schemas.microsoft.com/vstudio/debugger/natvis/2010\"/>\n",
                        )?;
                        write_file(
                            &root.join("src/visualizer.py"),
                            "# Metadata only; no debugger invocation.\n",
                        )?;
                    }
                    let call = "crate::\nowner(1)";
                    let selected = match shape {
                        "body" => format!(
                            "#[test]\nfn selected() {{ let value = {call}; assert_eq!(value, 1); }}\n"
                        ),
                        "parameter" => format!(
                            "#[cfg(test)]\nuse rstest::rstest;\n#[cfg(test)]\n#[rstest]\nfn selected(#[values({call})] x: i32) {{ assert_eq!(x, 1); }}\n"
                        ),
                        _ => format!("#[test]\nfn selected() {{ assert_eq!({call}, 1); }}\n"),
                    };
                    let file = root.join(if layout == "root" {
                        "src/lib.rs"
                    } else {
                        "src/selected.rs"
                    });
                    let declaration = match layout {
                        "file-backed" => "mod selected;\n",
                        "included" => "include!(\"selected.rs\");\n",
                        _ => selected.as_str(),
                    };
                    write_file(
                        &root.join("src/lib.rs"),
                        &format!(
                            "{attributes}\npub fn owner(x:i32)->i32 {{ if x>0 {{x}} else {{0}} }}\n{declaration}"
                        ),
                    )?;
                    if layout != "root" {
                        write_file(&file, &selected)?;
                    }
                    let files = if layout == "root" {
                        vec![file.clone()]
                    } else {
                        vec![root.join("src/lib.rs"), file.clone()]
                    };
                    let index = crate::analysis::facts::build_index(&root, &files)?;
                    assert_eq!(index.tests().len(), 1, "{case}: missing test");
                    let test = &index.tests()[0];
                    assert_eq!(test.file, file, "{case}: selected source");
                    assert!(
                        test.calls.iter().any(|call| call.name == "owner"),
                        "{case}: missing captured call"
                    );
                    assert!(
                        !index
                            .files()
                            .get(&file)
                            .ok_or("missing indexed file")?
                            .used_lexical_fallback,
                        "{case}: lexical fallback"
                    );
                    assert!(
                        index
                            .functions()
                            .iter()
                            .any(|owner| owner.name == "owner"
                                && !owner.source_role.is_evidence_role()),
                        "{case}: missing production owner"
                    );
                    let relative = if layout == "root" {
                        "src/lib.rs"
                    } else {
                        "src/selected.rs"
                    };
                    let result = inventory_changed_test_classified_seams_at_with_config_node(
                        &root,
                        &RiprConfig::default(),
                        Path::new(relative),
                        Some("selected"),
                    );
                    if admitted && layout != "included" {
                        let inventory = result.map_err(|error| format!("{case}: {error:?}"))?;
                        assert_eq!(inventory.selected_test_count, 1, "{case}: selected count");
                        assert!(
                            !inventory.classified.is_empty(),
                            "{case}: empty owner seams"
                        );
                        assert!(
                            inventory
                                .classified
                                .iter()
                                .all(|entry| entry.seam.owner() == "src/lib.rs::owner"),
                            "{case}: wrong owner"
                        );
                    } else {
                        assert!(
                            matches!(
                                result,
                                Err(TargetedTestInventoryError::Selector {
                                    kind: CHANGED_TEST_OWNER_UNRESOLVED,
                                    selected_test_count: 1,
                                    ..
                                })
                            ),
                            "{case}: {result:?}"
                        );
                    }
                    std::fs::remove_dir_all(root).map_err(|error| error.to_string())?;
                }
            }
        }
        Ok(())
    }

    #[test]
    fn changed_test_inventory_qualified_assertion_roots() -> Result<(), String> {
        let mut cases: Vec<(String, String, String, String, bool)> = Vec::new();
        for root in ["std", "core"] {
            for leaf in ["assert", "assert_eq", "assert_ne"] {
                for spelling in [format!("{root}::{leaf}"), format!("::{root} :: {leaf}")] {
                    let operands = match leaf {
                        "assert" => "crate::\nowner(1) == 1",
                        "assert_eq" => "crate::\nowner(1), 1",
                        _ => "crate::\nowner(1), 2",
                    };
                    cases.push((
                        spelling.clone(),
                        String::new(),
                        String::new(),
                        format!("{spelling}!({operands});"),
                        true,
                    ));
                }
            }
        }
        for root in ["pretty_assertions", "similar_asserts"] {
            for leaf in ["assert_eq", "assert_ne"] {
                cases.push((
                    format!("{root}-{leaf}"),
                    String::new(),
                    format!("[dev-dependencies]\n{root}=\"1\"\n"),
                    format!(
                        "{root}::{leaf}!(crate::\nowner(1), {});",
                        if leaf == "assert_eq" { 1 } else { 2 }
                    ),
                    true,
                ));
            }
        }
        let discarded = "mod fake { macro_rules! assert_eq { ($($t:tt)*) => { () } } pub(crate) use assert_eq; }\n";
        for (label, prefix, manifest, body, admitted) in [
            (
                "bare-shadow",
                "macro_rules! assert_eq { ($($t:tt)*) => { () } }\n",
                "",
                "std::assert_eq!(crate::owner(1), 1);",
                true,
            ),
            (
                "module-root",
                "mod std { macro_rules! assert_eq { ($($t:tt)*) => { () } } pub(crate) use assert_eq; }\n",
                "",
                "std::assert_eq!(crate::owner(1), 1);",
                false,
            ),
            (
                "import-root",
                discarded,
                "",
                "use crate::fake as std; std::assert_eq!(crate::owner(1), 1);",
                false,
            ),
            (
                "glob-root",
                discarded,
                "",
                "use crate::fake::*; std::assert_eq!(crate::owner(1), 1);",
                false,
            ),
            (
                "opaque-statement",
                "mod fake { macro_rules! assert_eq { ($($t:tt)*) => { () } } pub(crate) use assert_eq; }\nmacro_rules! introduce { () => { use crate::fake as std; } }\n",
                "",
                "introduce!(); std::assert_eq!(crate::owner(1), 1);",
                false,
            ),
            (
                "qualified-opaque-statement",
                "mod fake { macro_rules! assert_eq { ($($t:tt)*) => { () } } pub(crate) use assert_eq; }\n#[macro_export] macro_rules! introduce { () => { use crate::fake as std; } }\nmod pretty_assertions { pub(crate) use crate::introduce as assert_eq; }\n",
                "[dev-dependencies]\npretty_assertions=\"1\"\n",
                "pretty_assertions::assert_eq!(); std::assert_eq!(crate::owner(1), 1);",
                false,
            ),
            (
                "no-std-disabled-extern",
                "#![no_std]\n#[cfg(any())] extern crate std;\n",
                "",
                "std::assert_eq!(crate::owner(1), 1);",
                false,
            ),
            (
                "no-std-opaque-extern",
                "#![no_std]\n#[opaque] extern crate std;\n",
                "",
                "std::assert_eq!(crate::owner(1), 1);",
                false,
            ),
            (
                "no-std-unbound",
                "#![no_std]\n",
                "",
                "std::assert_eq!(crate::owner(1), 1);",
                false,
            ),
            (
                "no-std-explicit",
                "#![no_std]\nextern crate std;\n",
                "",
                "std::assert_eq!(crate::owner(1), 1);",
                true,
            ),
            (
                "no-std-core",
                "#![no_std]\n",
                "",
                "core::assert_eq!(crate::owner(1), 1);",
                true,
            ),
            (
                "no-prelude",
                "#![no_implicit_prelude]\nextern crate std;\n",
                "",
                "std::assert_eq!(crate::owner(1), 1);",
                false,
            ),
            (
                "std-package-alias",
                "",
                "[dependencies]\nstd={package=\"alternate\",path=\"alias\"}\n",
                "std::assert_eq!(crate::owner(1), 1);",
                false,
            ),
            (
                "drop-in-missing",
                "",
                "",
                "pretty_assertions::assert_eq!(crate::owner(1), 1);",
                false,
            ),
            (
                "drop-in-alias",
                "",
                "[dev-dependencies]\npretty_assertions={package=\"alternate\",path=\"alias\"}\n",
                "pretty_assertions::assert_eq!(crate::owner(1), 1);",
                false,
            ),
        ] {
            cases.push((
                label.into(),
                prefix.into(),
                manifest.into(),
                body.into(),
                admitted,
            ));
        }
        for (label, attribute, admitted) in [
            (
                "mixed-inactive-no-prelude",
                "#![cfg_attr(not(test), no_implicit_prelude, allow(dead_code))]",
                true,
            ),
            (
                "mixed-active-no-std",
                "#![cfg_attr(test, no_std, allow(dead_code))]",
                false,
            ),
            (
                "mixed-unknown-no-std",
                "#![cfg_attr(feature=\"maybe\", no_std, allow(dead_code))]",
                false,
            ),
            (
                "mixed-malformed-lint",
                "#![cfg_attr(not(test), no_std, allow(dead_code +))]",
                false,
            ),
            (
                "mixed-computed-reason",
                "#![cfg_attr(not(test), no_std, allow(dead_code, reason=concat!(\"why\")))]",
                false,
            ),
            (
                "mixed-opaque",
                "#![cfg_attr(not(test), no_std, opaque_attr)]",
                false,
            ),
            (
                "unsupported-no-std-value",
                "#![cfg_attr(not(test), no_std=\"opaque\")]",
                false,
            ),
            (
                "unsupported-no-std-list",
                "#![cfg_attr(not(test), no_std(opaque))]",
                false,
            ),
            (
                "unsupported-no-std-path",
                "#![cfg_attr(not(test), other::no_std)]",
                false,
            ),
            (
                "mixed-no-std",
                "#![cfg_attr(not(test), no_std, allow(dead_code))]",
                true,
            ),
            ("inactive-no-std", "#![cfg_attr(not(test), no_std)]", true),
            ("active-cfg-no-std", "#![cfg_attr(test, no_std)]", false),
            (
                "unknown-no-std",
                "#![cfg_attr(feature=\"maybe\", no_std)]",
                false,
            ),
            (
                "nested-no-std",
                "#![cfg_attr(not(test), cfg_attr(not(test), no_std))]",
                false,
            ),
            (
                "inactive-no-prelude",
                "#![cfg_attr(not(test), no_implicit_prelude)]",
                true,
            ),
            (
                "active-cfg-no-prelude",
                "#![cfg_attr(test, no_implicit_prelude)]",
                false,
            ),
            (
                "unknown-no-prelude",
                "#![cfg_attr(feature=\"maybe\", no_implicit_prelude)]",
                false,
            ),
            (
                "nested-no-prelude",
                "#![cfg_attr(not(test), cfg_attr(not(test), no_implicit_prelude))]",
                false,
            ),
        ] {
            cases.push((
                label.into(),
                format!("{attribute}\n"),
                String::new(),
                "std::assert_eq!(crate::owner(1), 1);".into(),
                admitted,
            ));
        }
        for (label, prefix, dependencies, body, admitted) in cases {
            let root = make_tempdir("qualified-assertion-root")?;
            write_file(
                &root.join("Cargo.toml"),
                &format!(
                    "[package]\nname=\"occurrence\"\nversion=\"0.1.0\"\nedition=\"2024\"\n{dependencies}"
                ),
            )?;
            if dependencies.contains("path=") {
                write_file(
                    &root.join("alias/Cargo.toml"),
                    "[package]\nname=\"alternate\"\nversion=\"0.1.0\"\nedition=\"2024\"\n",
                )?;
                write_file(
                    &root.join("alias/src/lib.rs"),
                    "#[macro_export] macro_rules! assert_eq { ($($t:tt)*) => { () } }\n",
                )?;
            }
            write_file(
                &root.join("src/lib.rs"),
                &format!(
                    "{prefix}pub fn owner(x:i32)->i32 {{ if x>0 {{x}} else {{0}} }}\n#[test] fn selected() {{ {body} }}\n"
                ),
            )?;
            let index = crate::analysis::facts::build_index(&root, &[root.join("src/lib.rs")])?;
            assert_eq!(index.tests().len(), 1, "{label}: indexed test");
            assert!(
                index.tests()[0]
                    .calls
                    .iter()
                    .any(|call| call.name == "owner"),
                "{label}: captured call"
            );
            assert!(
                index
                    .files()
                    .iter()
                    .all(|(_, file)| !file.used_lexical_fallback),
                "{label}: parser premise"
            );
            let candidates = inventory_changed_test_classified_seams_at_with_config_node(
                &root,
                &RiprConfig::default(),
                Path::new("src/lib.rs"),
                Some("selected"),
            );
            if admitted {
                let candidates = candidates.map_err(|error| format!("{label}: {error:?}"))?;
                assert_eq!(candidates.selected_test_count, 1, "{label}: selected test");
                assert!(
                    !candidates.classified.is_empty(),
                    "{label}: nonempty owner seams"
                );
                assert!(
                    candidates
                        .classified
                        .iter()
                        .all(|entry| entry.seam.owner() == "src/lib.rs::owner"),
                    "{label}: owner identity"
                );
            } else {
                assert!(
                    matches!(
                        candidates,
                        Err(TargetedTestInventoryError::Selector {
                            kind: CHANGED_TEST_OWNER_UNRESOLVED,
                            selected_test_count: 1,
                            ..
                        })
                    ),
                    "{label}: {candidates:?}"
                );
            }
            std::fs::remove_dir_all(root).map_err(|error| error.to_string())?;
        }
        Ok(())
    }

    #[test]
    fn changed_test_inventory_exact_occurrence_no_implicit_prelude_binding() -> Result<(), String> {
        for layout in ["root", "file-backed"] {
            for rebound in [false, true] {
                for shape in ["assertion", "body"] {
                    let case = format!("{layout}/{rebound}/{shape}");
                    let root =
                        make_tempdir(&format!("targeted-prelude-{layout}-{rebound}-{shape}"))?;
                    write_file(
                        &root.join("Cargo.toml"),
                        "[package]\nname=\"occurrence\"\nversion=\"0.1.0\"\nedition=\"2024\"\n",
                    )?;
                    let imports = if rebound {
                        "extern crate std as real_std;\nmod std { pub use crate::real_std::assert_eq; }\n"
                    } else {
                        "extern crate std;\n"
                    };
                    let call = "crate::\nowner(1)";
                    let selected = if shape == "body" {
                        format!(
                            "#[test] fn selected() {{ let value={call}; std::assert_eq!(value,1); }}\n"
                        )
                    } else {
                        format!("#[test] fn selected() {{ std::assert_eq!({call},1); }}\n")
                    };
                    let file = root.join(if layout == "root" {
                        "src/lib.rs"
                    } else {
                        "src/selected.rs"
                    });
                    let declaration = if layout == "root" {
                        selected.as_str()
                    } else {
                        "mod selected;\n"
                    };
                    write_file(
                        &root.join("src/lib.rs"),
                        &format!(
                            "#![no_implicit_prelude]\n{imports}pub fn owner(x:i32)->i32 {{ if x>0 {{x}} else {{0}} }}\n{declaration}"
                        ),
                    )?;
                    if layout != "root" {
                        write_file(&file, &format!("use crate::std;\n{selected}"))?;
                    }
                    let files = if layout == "root" {
                        vec![root.join("src/lib.rs")]
                    } else {
                        vec![root.join("src/lib.rs"), file.clone()]
                    };
                    let index = crate::analysis::facts::build_index(&root, &files)?;
                    assert_eq!(index.tests().len(), 1, "{case}: missing indexed test");
                    let test = &index.tests()[0];
                    assert_eq!(test.file, file, "{case}: wrong source");
                    assert!(
                        test.calls.iter().any(|call| call.name == "owner"),
                        "{case}: missing captured owner"
                    );
                    assert!(
                        !index
                            .files()
                            .get(&file)
                            .ok_or("missing indexed file")?
                            .used_lexical_fallback,
                        "{case}: lexical fallback"
                    );
                    assert!(
                        index
                            .functions()
                            .iter()
                            .any(|owner| owner.name == "owner"
                                && !owner.source_role.is_evidence_role()),
                        "{case}: missing production owner"
                    );
                    let syntax = super::super::classify::OwnerPinSyntax::default();
                    assert!(
                        syntax.targeted_source_provenance_is_admitted(test, &index),
                        "{case}: preserving source refused"
                    );
                    assert!(
                        !syntax.targeted_macro_binding_is_unambiguous(
                            test,
                            test.start_line,
                            "assert_eq",
                            &index
                        ),
                        "{case}: no-implicit-prelude binding refusal disappeared"
                    );
                    let relative = if layout == "root" {
                        "src/lib.rs"
                    } else {
                        "src/selected.rs"
                    };
                    let result = inventory_changed_test_classified_seams_at_with_config_node(
                        &root,
                        &RiprConfig::default(),
                        Path::new(relative),
                        Some("selected"),
                    );
                    if shape == "body" {
                        let inventory = result.map_err(|error| format!("{case}: {error:?}"))?;
                        assert_eq!(inventory.selected_test_count, 1, "{case}: selected count");
                        assert!(
                            !inventory.classified.is_empty(),
                            "{case}: empty direct owner"
                        );
                        assert!(
                            inventory
                                .classified
                                .iter()
                                .all(|entry| entry.seam.owner() == "src/lib.rs::owner"),
                            "{case}: wrong owner"
                        );
                    } else {
                        assert!(
                            matches!(
                                result,
                                Err(TargetedTestInventoryError::Selector {
                                    kind: CHANGED_TEST_OWNER_UNRESOLVED,
                                    selected_test_count: 1,
                                    ..
                                })
                            ),
                            "{case}: unproven prelude operand acquired authority: {result:?}"
                        );
                    }
                    std::fs::remove_dir_all(root).map_err(|error| error.to_string())?;
                }
            }
        }
        Ok(())
    }

    #[test]
    fn changed_test_inventory_exact_occurrence_enclosing_context() -> Result<(), String> {
        for (label, prefix, suffix, admitted) in [
            ("plain", "", "", true),
            ("test-cfg", "#[cfg(test)] mod available {", "}", true),
            ("false-cfg", "#[cfg(any())] mod unavailable {", "}", false),
            ("lint", "#[allow(dead_code)] mod available {", "}", true),
            (
                "inert-cfg-attr",
                "#[cfg_attr(test, allow(dead_code))] mod available {",
                "}",
                true,
            ),
            (
                "inactive-opaque",
                "#[cfg_attr(not(test), opaque_attr)] mod available {",
                "}",
                true,
            ),
            (
                "active-opaque",
                "#[cfg_attr(test, opaque_attr)] mod unavailable {",
                "}",
                false,
            ),
            (
                "qualified-lookalike",
                "#[foreign::allow(dead_code)] mod unavailable {",
                "}",
                false,
            ),
            ("opaque", "#[opaque_attr] mod unavailable {", "}", false),
            (
                "nested-active-opaque",
                "#[cfg_attr(test, cfg_attr(test, opaque_attr))] mod unavailable {",
                "}",
                false,
            ),
            (
                "nested-inactive-opaque",
                "#[cfg_attr(test, cfg_attr(not(test), opaque_attr))] mod available {",
                "}",
                true,
            ),
            (
                "unknown-inert",
                "#[cfg_attr(feature = \"maybe\", allow(dead_code))] mod available {",
                "}",
                true,
            ),
            (
                "unknown-opaque",
                "#[cfg_attr(feature = \"maybe\", opaque_attr)] mod unavailable {",
                "}",
                false,
            ),
            ("dormant", "fn dormant() {", "}", false),
        ] {
            for shape in ["assertion", "body", "parameter"] {
                let root = make_tempdir(&format!("targeted-context-{label}-{shape}"))?;
                write_file(
                    &root.join("Cargo.toml"),
                    "[package]\nname = \"occurrence\"\nversion = \"0.1.0\"\nedition = \"2024\"\n[dev-dependencies]\nrstest = { version = \"=0.27.0\", default-features = false }\n",
                )?;
                let call = "crate::\nowner(1)";
                let selected = match shape {
                    "body" => format!(
                        "#[test]\nfn selected() {{ let value = {call}; assert_eq!(value, 1); }}"
                    ),
                    "parameter" => format!(
                        "#[cfg(test)]\nuse rstest::rstest;\n#[cfg(test)]\n#[rstest]\nfn selected(#[values({call})] x: i32) {{ assert_eq!(x, 1); }}"
                    ),
                    _ => format!("#[test]\nfn selected() {{ assert_eq!({call}, 1); }}"),
                };
                let file = root.join("src/lib.rs");
                write_file(
                    &file,
                    &format!(
                        "pub fn owner(x:i32)->i32 {{ if x>0 {{x}} else {{0}} }}\n{prefix}\n{selected}\n{suffix}\n"
                    ),
                )?;
                let index =
                    crate::analysis::facts::build_index(&root, std::slice::from_ref(&file))?;
                assert_eq!(index.tests().len(), 1, "{label}/{shape}: missing test");
                assert!(
                    index.tests()[0]
                        .calls
                        .iter()
                        .any(|call| call.name == "owner")
                );
                assert!(
                    !index
                        .files()
                        .get(&file)
                        .ok_or("missing indexed file")?
                        .used_lexical_fallback
                );
                assert!(index.functions().iter().any(|owner| owner.name == "owner"));
                let result = inventory_changed_test_classified_seams_at_with_config_node(
                    &root,
                    &RiprConfig::default(),
                    Path::new("src/lib.rs"),
                    Some("selected"),
                );
                if admitted {
                    let inventory =
                        result.map_err(|error| format!("{label}/{shape}: {error:?}"))?;
                    assert_eq!(inventory.selected_test_count, 1);
                    assert!(!inventory.classified.is_empty());
                    assert!(
                        inventory
                            .classified
                            .iter()
                            .all(|entry| entry.seam.owner() == "src/lib.rs::owner")
                    );
                } else {
                    assert!(
                        matches!(
                            result,
                            Err(TargetedTestInventoryError::Selector {
                                kind: CHANGED_TEST_OWNER_UNRESOLVED,
                                selected_test_count: 1,
                                ..
                            })
                        ),
                        "{label}/{shape}: {result:?}"
                    );
                }
                std::fs::remove_dir_all(root).map_err(|error| error.to_string())?;
            }
        }
        Ok(())
    }

    #[test]
    fn changed_test_inventory_exact_occurrence_known_empty_macro_stays_masked() -> Result<(), String>
    {
        let root = make_tempdir("targeted-occurrence-empty-macro")?;
        write_file(
            &root.join("Cargo.toml"),
            "[package]\nname = \"occurrence\"\nversion = \"0.1.0\"\nedition = \"2024\"\n",
        )?;
        let prefix = r#"
pub struct Alpha;
impl Alpha { pub fn new(x: i32) -> i32 { if x > 0 { x } else { 0 } } }
macro_rules! noop { ($($ignored:tt)*) => {}; }
"#;
        for (body, admitted) in [
            (
                "noop!(foreign::Alpha::new(1)); assert_eq!(Alpha::new(2), 2);",
                true,
            ),
            ("assert_eq!(Alpha::new(2), 2);", true),
            // Source-only unresolved-qualifier control: removing the empty
            // macro must not let the foreign occurrence borrow Alpha's owner.
            ("assert_eq!(foreign::Alpha::new(1), 1);", false),
        ] {
            let file = root.join("src/lib.rs");
            write_file(
                &file,
                &format!("{prefix}#[test] fn selected() {{ {body} }}\n"),
            )?;
            let index = crate::analysis::facts::build_index(&root, &[file])?;
            assert_eq!(index.tests().len(), 1, "{body}: indexed test");
            assert!(
                index.tests()[0].calls.iter().any(|call| call.name == "new"),
                "{body}: captured call"
            );
            assert!(
                index
                    .files()
                    .iter()
                    .all(|(_, file)| !file.used_lexical_fallback),
                "{body}: parser premise"
            );
            let result = inventory_changed_test_classified_seams_at_with_config_node(
                &root,
                &RiprConfig::default(),
                Path::new("src/lib.rs"),
                Some("selected"),
            );
            if admitted {
                let inventory = result?;
                assert_eq!(inventory.selected_test_count, 1);
                assert_eq!(inventory.direct_call_names, ["new"]);
                assert!(!inventory.classified.is_empty(), "{body}");
                assert!(
                    inventory
                        .classified
                        .iter()
                        .all(|entry| { entry.seam.owner() == "src/lib.rs::impl Alpha::new" }),
                    "{body}"
                );
            } else {
                assert!(
                    matches!(
                        result,
                        Err(TargetedTestInventoryError::Selector {
                            kind: CHANGED_TEST_OWNER_UNRESOLVED,
                            selected_test_count: 1,
                            ..
                        })
                    ),
                    "{body}: {result:?}"
                );
            }
        }
        std::fs::remove_dir_all(root).map_err(|error| error.to_string())
    }

    #[test]
    fn changed_test_inventory_exact_occurrence_declaration_only_invalidation() -> Result<(), String>
    {
        let root = make_tempdir("targeted-occurrence-declaration-currentness")?;
        write_file(
            &root.join("Cargo.toml"),
            "[package]\nname = \"occurrence\"\nversion = \"0.1.0\"\nedition = \"2024\"\n",
        )?;
        let source = "pub struct Alpha;\nimpl Alpha { pub fn new(x: i32) -> i32 { if x > 0 { x } else { 0 } } }\n#[test]\nfn selected() { assert_eq!(Alpha::new(1), 1); }\n";
        let file = root.join("src/lib.rs");
        write_file(&file, source)?;
        let select = || {
            inventory_changed_test_classified_seams_at_with_config_node(
                &root,
                &RiprConfig::default(),
                Path::new("src/lib.rs"),
                Some("selected"),
            )
        };
        let cold = select()?;
        let warm = select()?;
        assert!(!cold.classified.is_empty());
        assert!(!warm.classified.is_empty());
        assert_eq!(cold.selected_test_count, 1);
        assert_eq!(warm.selected_test_count, 1);
        assert_eq!(
            cold.classified
                .iter()
                .map(|entry| entry.seam.id())
                .collect::<Vec<_>>(),
            warm.classified
                .iter()
                .map(|entry| entry.seam.id())
                .collect::<Vec<_>>()
        );
        // Keep the test/call and impl body exact. A declaration-only alias
        // change must not borrow a prior run's parser/binding decision.
        write_file(
            &file,
            &source.replacen(
                "pub struct Alpha;",
                "pub struct Beta;\ntype Alpha = Beta;",
                1,
            ),
        )?;
        let result = select();
        std::fs::remove_dir_all(root).map_err(|error| error.to_string())?;
        assert!(
            matches!(
                result,
                Err(TargetedTestInventoryError::Selector {
                    kind: CHANGED_TEST_OWNER_UNRESOLVED,
                    selected_test_count: 1,
                    ..
                })
            ),
            "{result:?}"
        );
        Ok(())
    }

    #[test]
    fn changed_test_inventory_keeps_distinct_qualified_constructor_owners() -> Result<(), String> {
        let root = make_tempdir("targeted-qualified-constructors")?;
        write_file(
            &root.join("src/lib.rs"),
            r#"
pub struct Alpha;
impl Alpha { pub fn new(x: i32) -> i32 { if x > 0 { x } else { 0 } } }
pub struct Beta;
impl Beta { pub fn new(x: i32) -> i32 { if x > 5 { x } else { 5 } } }
#[test] fn selected() {
    assert_eq!(crate::Alpha::new(1), 1);
    assert_eq!(crate::Beta::new(6), 6);
}
"#,
        )?;
        let inventory = inventory_changed_test_classified_seams_at_with_config_node(
            &root,
            &RiprConfig::default(),
            Path::new("src/lib.rs"),
            Some("selected"),
        )?;
        let owners = inventory
            .classified
            .iter()
            .map(|entry| entry.seam.owner())
            .collect::<BTreeSet<_>>();
        if owners != BTreeSet::from(["src/lib.rs::impl Alpha::new", "src/lib.rs::impl Beta::new"])
            || inventory.direct_call_names != ["new"]
        {
            return Err(format!(
                "qualified constructors lost owner identity: {owners:?}"
            ));
        }
        std::fs::remove_dir_all(root).map_err(|error| error.to_string())
    }

    #[test]
    fn changed_test_inventory_refuses_unresolved_call_identity() -> Result<(), String> {
        for (label, setup, call) in [
            ("receiver", "", "unknown.new(1)"),
            ("foreign-path", "", "foreign::Alpha::new(1)"),
            ("alias", "type Alias = Alpha;", "Alias::new(1)"),
            ("rename", "use foreign::Beta as Alpha;", "Alpha::new(1)"),
            ("foreign-free", "", "foreign::owner(1)"),
            ("foreign-import", "use foreign::owner;", "owner(1)"),
            ("mixed", "", "{ owner(1); unknown.new(1) }"),
            (
                "same-line",
                "",
                "{ crate::Alpha::new(1); foreign::Alpha::new(2) }",
            ),
            ("generic", "", "Alpha::<u8>::new(1)"),
            (
                "spaced-foreign",
                "",
                "{ owner(1); foreign :: Alpha :: new(1) }",
            ),
            ("raw-foreign", "", "{ owner(1); foreign::r#Alpha::new(1) }"),
            ("raw-free", "", "foreign::r#owner(1)"),
            ("mixed-raw-free", "", "{ owner(1); foreign::r#owner(2) }"),
            ("receiver-newline", "", "{ owner(1); unknown.\n owner(1) }"),
            ("generic-parameter", "", "{ owner(1); T::new(1) }"),
            (
                "free-alias",
                "use owner as renamed;",
                "{ owner(1); renamed(1) }",
            ),
            (
                "multiline-foreign",
                "",
                "{ owner(1); foreign::\n Alpha::new(1) }",
            ),
        ] {
            let root = make_tempdir(&format!("targeted-unresolved-{label}"))?;
            let parameters = if label == "generic-parameter" {
                "<T>"
            } else {
                ""
            };
            write_file(
                &root.join("src/lib.rs"),
                &format!(
                    r#"
pub struct Alpha;
impl Alpha {{ pub fn new(x: i32) -> i32 {{ if x > 0 {{ x }} else {{ 0 }} }} }}
pub fn owner(x: i32) -> i32 {{ if x > 0 {{ x }} else {{ 0 }} }}
{setup}
#[test] fn selected{parameters}() {{ assert_eq!({call}, 1); }}
"#
                ),
            )?;
            let result = inventory_changed_test_classified_seams_at_with_config_node(
                &root,
                &RiprConfig::default(),
                Path::new("src/lib.rs"),
                Some("selected"),
            );
            std::fs::remove_dir_all(root).map_err(|error| error.to_string())?;
            match result {
                Err(TargetedTestInventoryError::Selector {
                    kind: CHANGED_TEST_OWNER_UNRESOLVED,
                    selected_test_count: 1,
                    ..
                }) => {}
                other => {
                    return Err(format!(
                        "{label} must retain a named unresolved limitation: {other:?}"
                    ));
                }
            }
        }
        Ok(())
    }

    #[test]
    fn changed_test_inventory_refuses_competing_bare_bindings() -> Result<(), String> {
        let body =
            "let _ = std::collections::BTreeMap::<usize, usize>::new(); assert_eq!(owner(1), 1);";
        let mut controls = [
            "use crate::support::owner;",
            "use self::support::{owner};",
            "use crate::support::*;",
            "use crate::{support::*};",
            "use crate::support::r#owner;",
            "use crate::support::{r#owner};",
            "use crate::support::owner as r#owner;",
        ]
        .into_iter()
        .map(|import| {
            (
                import.to_string(),
                format!(
                    "#[cfg(test)]\nmod support {{\n    pub fn owner(x: i32) -> i32 {{ x }}\n}}\n#[test] fn selected() {{ {import} {body} }}"
                ),
            )
        })
        .collect::<Vec<_>>();
        controls.push((
            "lexical-support".into(),
            format!("#[cfg(test)]\nmod support {{\n    pub fn owner(x: i32) -> i32 {{ x }}\n    #[test] fn selected() {{ {body} }}\n}}"),
        ));
        controls.push((
            "module-value".into(),
            format!("#[cfg(test)]\nmod tests {{\n    const owner: fn(i32) -> i32 = |x| x;\n    #[test] fn selected() {{ {body} }}\n}}"),
        ));
        for (label, tests) in controls {
            let root = make_tempdir("targeted-competing-bare-binding")?;
            write_file(
                &root.join("src/lib.rs"),
                &format!(
                    r#"
pub fn owner(x: i32) -> i32 {{ if x > 0 {{ x }} else {{ 0 }} }}
pub struct Alpha;
impl Alpha {{ pub fn new(x: i32) -> i32 {{ if x > 0 {{ x }} else {{ 0 }} }} }}
pub struct Beta;
impl Beta {{ pub fn new(x: i32) -> i32 {{ if x > 1 {{ x }} else {{ 1 }} }} }}
{tests}
"#
                ),
            )?;
            if label != "module-value" {
                let index = crate::analysis::facts::build_index(&root, &[root.join("src/lib.rs")])?;
                assert!(
                    index.functions().iter().any(|function| {
                        function.name == "owner" && function.source_role.is_evidence_role()
                    }),
                    "{label}: fixture must contain the competing evidence-only helper"
                );
            }
            let result = inventory_changed_test_classified_seams_at_with_config_node(
                &root,
                &RiprConfig::default(),
                Path::new("src/lib.rs"),
                Some("selected"),
            );
            std::fs::remove_dir_all(root).map_err(|error| error.to_string())?;
            match result {
                Err(TargetedTestInventoryError::Selector {
                    kind: CHANGED_TEST_OWNER_UNRESOLVED,
                    selected_test_count: 1,
                    ..
                }) => {}
                other => {
                    return Err(format!(
                        "{label} must refuse competing bare binding: {other:?}"
                    ));
                }
            }
        }
        Ok(())
    }

    #[test]
    fn changed_test_inventory_preserves_exact_constructor_owner() -> Result<(), String> {
        let root = make_tempdir("targeted-exact-constructor")?;
        write_file(
            &root.join("src/lib.rs"),
            r#"
pub struct lower;
impl lower { pub fn new(x: i32) -> i32 { if x > 0 { x } else { 0 } } }
pub struct Beta;
impl Beta { pub fn new(x: i32) -> i32 { if x > 5 { x } else { 5 } } }
#[test] fn selected() { assert_eq!(crate::lower::new(1), 1); }
"#,
        )?;
        let inventory = inventory_changed_test_classified_seams_at_with_config_node(
            &root,
            &RiprConfig::default(),
            Path::new("src/lib.rs"),
            Some("selected"),
        )?;
        let owners = inventory
            .classified
            .iter()
            .map(|entry| entry.seam.owner())
            .collect::<BTreeSet<_>>();
        if owners != BTreeSet::from(["src/lib.rs::impl lower::new"]) {
            return Err(format!(
                "same-name sibling leaked into selected owner seams: {owners:?}"
            ));
        }
        std::fs::remove_dir_all(root).map_err(|error| error.to_string())
    }

    #[test]
    fn changed_test_inventory_refuses_shadowed_and_nested_constructor_paths() -> Result<(), String>
    {
        for import in [
            "use crate::support::Alpha;",
            "use self::support::{Alpha};",
            "use crate::support::*;",
            "use crate::{support::*};",
            "use crate::support::r#Alpha;",
            "use crate::support::{r#Alpha};",
            "use crate::support::Alpha as r#Alpha;",
            "use crate::support::Alpha::{self};",
        ] {
            let root = make_tempdir("targeted-import-shadowed-constructor")?;
            write_file(
                &root.join("src/lib.rs"),
                &format!(
                    r#"
pub struct Alpha;
impl Alpha {{ pub fn new(x: i32) -> i32 {{ if x > 0 {{ x }} else {{ 0 }} }} }}
#[cfg(test)] mod support {{
    pub struct Alpha;
    impl Alpha {{ pub fn new(x: i32) -> i32 {{ if x > 1 {{ x }} else {{ 1 }} }} }}
}}
#[test] fn selected() {{ {import} assert_eq!(Alpha::new(1), 1); }}
#[test] fn explicit() {{ {import} assert_eq!(crate::Alpha::new(1), 1); }}
"#
                ),
            )?;
            let result = inventory_changed_test_classified_seams_at_with_config_node(
                &root,
                &RiprConfig::default(),
                Path::new("src/lib.rs"),
                Some("selected"),
            );
            let explicit = inventory_changed_test_classified_seams_at_with_config_node(
                &root,
                &RiprConfig::default(),
                Path::new("src/lib.rs"),
                Some("explicit"),
            )?;
            let explicit_owners = explicit
                .classified
                .iter()
                .map(|entry| entry.seam.owner())
                .collect::<BTreeSet<_>>();
            if explicit.selected_test_count != 1
                || explicit_owners != BTreeSet::from(["src/lib.rs::impl Alpha::new"])
            {
                return Err(format!(
                    "{import} changed explicit root owner: {explicit_owners:?}"
                ));
            }
            std::fs::remove_dir_all(root).map_err(|error| error.to_string())?;
            match result {
                Err(TargetedTestInventoryError::Selector {
                    kind: CHANGED_TEST_OWNER_UNRESOLVED,
                    selected_test_count: 1,
                    ..
                }) => {}
                other => return Err(format!("{import} must refuse shadowed owner: {other:?}")),
            }
        }
        for call in ["Alpha::new(1)", "crate::first::Alpha::new(1)"] {
            let root = make_tempdir("targeted-shadowed-constructor")?;
            write_file(
                &root.join("src/lib.rs"),
                &format!(
                    r#"
pub struct Alpha;
impl Alpha {{ pub fn new(x: i32) -> i32 {{ if x > 0 {{ x }} else {{ 0 }} }} }}
mod first {{ pub struct Alpha; impl Alpha {{ pub fn new(x: i32) -> i32 {{ if x > 1 {{ x }} else {{ 1 }} }} }} }}
#[cfg(test)] mod tests {{
    struct Alpha;
    impl Alpha {{ fn new(x: i32) -> i32 {{ x }} }}
    #[test] fn selected() {{ assert_eq!({call}, 1); }}
}}
"#
                ),
            )?;
            let result = inventory_changed_test_classified_seams_at_with_config_node(
                &root,
                &RiprConfig::default(),
                Path::new("src/lib.rs"),
                Some("selected"),
            );
            std::fs::remove_dir_all(root).map_err(|error| error.to_string())?;
            match result {
                Err(TargetedTestInventoryError::Selector {
                    kind: CHANGED_TEST_OWNER_UNRESOLVED,
                    selected_test_count: 1,
                    ..
                }) => {}
                other => {
                    return Err(format!(
                        "shadowed/nested path must stay unresolved: {other:?}"
                    ));
                }
            }
        }
        Ok(())
    }

    const GENERATED_SKIP_PREDICATE: &str = concat!(
        "pub fn discounted_total(amount: i32, threshold: i32) -> i32 {\n",
        "    if amount >= threshold { amount - 10 } else { amount }\n",
        "}\n",
    );

    fn write_predicate_file(root: &Path, relative: &str) -> Result<(), String> {
        write_file(&root.join(relative), GENERATED_SKIP_PREDICATE)
    }

    fn inventoried_files(seams: &[RepoSeam]) -> BTreeSet<String> {
        seams
            .iter()
            .map(|seam| seam.file().to_string_lossy().replace('\\', "/"))
            .collect()
    }

    fn classified_files(classified: &[ClassifiedSeam]) -> BTreeSet<String> {
        classified
            .iter()
            .map(|entry| entry.seam.file().to_string_lossy().replace('\\', "/"))
            .collect()
    }

    fn require_hand_written_and_no_generated(
        files: &BTreeSet<String>,
        hand_written: &str,
        generated: &[&str],
    ) -> Result<(), String> {
        if !files.contains(hand_written) {
            return Err(format!(
                "hand-written {hand_written} must still produce seams, got {files:?}"
            ));
        }
        let leaked: Vec<&str> = generated
            .iter()
            .copied()
            .filter(|path| files.contains(*path))
            .collect();
        if !leaked.is_empty() {
            return Err(format!(
                "generated Rust skipped by `ripr check` must not become seams, leaked {leaked:?} from {files:?}"
            ));
        }
        Ok(())
    }

    #[test]
    fn given_generated_rust_conventions_when_repo_inventory_runs_then_those_files_are_not_seams()
    -> Result<(), String> {
        let root = make_tempdir("generated-conventions")?;
        write_predicate_file(&root, "src/lib.rs")?;
        write_predicate_file(&root, "src/bindings.rs")?;
        write_predicate_file(&root, "src/schema.rs")?;
        write_predicate_file(&root, "src/generated.rs")?;
        write_predicate_file(&root, "src/model.gen.rs")?;
        write_predicate_file(&root, "src/model_generated.rs")?;
        write_predicate_file(&root, "src/generated_model.rs")?;
        write_predicate_file(&root, "src/gen/model.rs")?;
        write_predicate_file(&root, "src/generated/model.rs")?;
        write_predicate_file(&root, "src/out/model.rs")?;

        let seams = inventory_seams_at_with_config(&root, &RiprConfig::default())?;
        let files = inventoried_files(&seams);
        require_hand_written_and_no_generated(
            &files,
            "src/lib.rs",
            &[
                "src/bindings.rs",
                "src/schema.rs",
                "src/generated.rs",
                "src/model.gen.rs",
                "src/model_generated.rs",
                "src/generated_model.rs",
                "src/gen/model.rs",
                "src/generated/model.rs",
                "src/out/model.rs",
            ],
        )?;

        let report =
            inventory_classified_seams_report_at_with_config(&root, &RiprConfig::default())?;
        if report.classified.is_empty() {
            return Err("classified inventory must still see src/lib.rs".into());
        }
        require_hand_written_and_no_generated(
            &classified_files(&report.classified),
            "src/lib.rs",
            &[
                "src/bindings.rs",
                "src/schema.rs",
                "src/generated.rs",
                "src/model.gen.rs",
                "src/model_generated.rs",
                "src/generated_model.rs",
                "src/gen/model.rs",
                "src/generated/model.rs",
                "src/out/model.rs",
            ],
        )?;
        let skipped: BTreeSet<String> = report
            .skipped_generated
            .iter()
            .map(|path| path.to_string_lossy().replace('\\', "/"))
            .collect();
        for expected in [
            "src/bindings.rs",
            "src/schema.rs",
            "src/generated.rs",
            "src/model.gen.rs",
            "src/model_generated.rs",
            "src/generated_model.rs",
            "src/gen/model.rs",
            "src/generated/model.rs",
            "src/out/model.rs",
        ] {
            if !skipped.contains(expected) {
                return Err(format!(
                    "classified report must thread skipped generated path {expected}, got {skipped:?}"
                ));
            }
        }
        if skipped.contains("src/lib.rs") {
            return Err(format!(
                "hand-written src/lib.rs must not be listed as skipped, got {skipped:?}"
            ));
        }
        let _ = std::fs::remove_dir_all(&root);
        Ok(())
    }

    #[test]
    fn given_near_miss_rust_names_when_repo_inventory_runs_then_hand_written_files_stay_seams()
    -> Result<(), String> {
        let root = make_tempdir("generated-near-miss")?;
        write_predicate_file(&root, "src/lib.rs")?;
        write_predicate_file(&root, "src/bind.rs")?;
        write_predicate_file(&root, "src/engine.rs")?;
        write_predicate_file(&root, "src/ffi.rs")?;
        write_predicate_file(&root, "src/out_of_band.rs")?;

        let files = inventoried_files(&inventory_seams_at_with_config(
            &root,
            &RiprConfig::default(),
        )?);
        for expected in [
            "src/lib.rs",
            "src/bind.rs",
            "src/engine.rs",
            "src/ffi.rs",
            "src/out_of_band.rs",
        ] {
            if !files.contains(expected) {
                return Err(format!(
                    "near-miss {expected} is not a generated convention and must stay a seam, got {files:?}"
                ));
            }
        }
        let _ = std::fs::remove_dir_all(&root);
        Ok(())
    }

    #[test]
    fn given_generator_header_only_ffi_when_repo_inventory_runs_then_file_is_not_a_seam()
    -> Result<(), String> {
        // #4756 is now landed: inventory must share its generated-source authority.
        let root = make_tempdir("generated-header-not-absorbed")?;
        write_predicate_file(&root, "src/lib.rs")?;
        write_file(
            &root.join("src/ffi.rs"),
            concat!(
                "// @generated by bindgen\n",
                "pub fn discounted_total(amount: i32, threshold: i32) -> i32 {\n",
                "    if amount >= threshold { amount - 10 } else { amount }\n",
                "}\n",
            ),
        )?;
        let files = inventoried_files(&inventory_seams_at_with_config(
            &root,
            &RiprConfig::default(),
        )?);
        if files.contains("src/ffi.rs") {
            return Err(format!(
                "header-only src/ffi.rs must share the diff exclusion, got {files:?}"
            ));
        }
        if !files.contains("src/lib.rs") {
            return Err("the non-generated positive control must remain inventoried".to_string());
        }
        let _ = std::fs::remove_dir_all(&root);
        Ok(())
    }

    #[test]
    fn given_configured_generated_pattern_when_repo_inventory_runs_then_matching_file_is_not_a_seam()
    -> Result<(), String> {
        let root = make_tempdir("generated-configured-pattern")?;
        write_predicate_file(&root, "src/lib.rs")?;
        write_predicate_file(&root, "src/ffi.rs")?;
        let config = crate::config::tests_only_parse(
            "[languages.rust]\ngenerated_file_patterns = [\"src/ffi.rs\"]\n",
        )
        .map_err(|error| format!("fixture config parses: {error}"))?;

        let default_files = inventoried_files(&inventory_seams_at_with_config(
            &root,
            &RiprConfig::default(),
        )?);
        if !default_files.contains("src/ffi.rs") {
            return Err(format!(
                "src/ffi.rs must remain a seam without a matching pattern, got {default_files:?}"
            ));
        }

        let configured_files = inventoried_files(&inventory_seams_at_with_config(&root, &config)?);
        require_hand_written_and_no_generated(&configured_files, "src/lib.rs", &["src/ffi.rs"])?;
        let _ = std::fs::remove_dir_all(&root);
        Ok(())
    }

    #[test]
    fn given_only_generated_file_bytes_change_when_cache_key_is_rebuilt_then_identity_is_stable()
    -> Result<(), String> {
        let _seam_limit_mutators = hold_seam_limit_mutators();
        let root = make_tempdir("generated-cache-identity")?;
        write_predicate_file(&root, "src/lib.rs")?;
        write_predicate_file(&root, "src/bindings.rs")?;
        let before = collect_workspace_state(&root, &RiprConfig::default())?.cache_key();

        write_file(
            &root.join("src/bindings.rs"),
            concat!(
                "pub fn discounted_total(amount: i32, threshold: i32) -> i32 {\n",
                "    if amount >= threshold { amount - 11 } else { amount }\n",
                "}\n",
            ),
        )?;
        let after_generated = collect_workspace_state(&root, &RiprConfig::default())?.cache_key();
        if after_generated.files_content_hash != before.files_content_hash {
            return Err(
                "editing a generated Rust file that check skips must not change the inventory cache identity"
                    .into(),
            );
        }

        write_file(
            &root.join("src/lib.rs"),
            concat!(
                "pub fn discounted_total(amount: i32, threshold: i32) -> i32 {\n",
                "    if amount >= threshold { amount - 12 } else { amount }\n",
                "}\n",
            ),
        )?;
        let after_hand_written =
            collect_workspace_state(&root, &RiprConfig::default())?.cache_key();
        if after_hand_written.files_content_hash == before.files_content_hash {
            return Err(
                "editing a hand-written production file must still change the inventory cache identity"
                    .into(),
            );
        }
        let _ = std::fs::remove_dir_all(&root);
        Ok(())
    }

    #[test]
    fn given_generated_bindings_with_inline_test_when_classified_inventory_runs_then_grip_does_not_credit_them()
    -> Result<(), String> {
        let root = make_tempdir("generated-no-false-grip")?;
        write_predicate_file(&root, "src/lib.rs")?;
        write_file(
            &root.join("src/bindings.rs"),
            concat!(
                "pub fn discounted_total(amount: i32, threshold: i32) -> i32 {\n",
                "    if amount >= threshold { amount - 10 } else { amount }\n",
                "}\n",
                "#[cfg(test)]\n",
                "mod tests {\n",
                "    #[test]\n",
                "    fn discounted_total_boundary() {\n",
                "        assert_eq!(super::discounted_total(100, 100), 90);\n",
                "    }\n",
                "}\n",
            ),
        )?;
        write_file(
            &root.join("tests/pricing.rs"),
            concat!(
                "#[test]\n",
                "fn discounted_total_runs() {\n",
                "    let _ = discounted_total(1, 1);\n",
                "}\n",
            ),
        )?;

        let classified = inventory_classified_seams_at(&root)?;
        require_hand_written_and_no_generated(
            &classified_files(&classified),
            "src/lib.rs",
            &["src/bindings.rs"],
        )?;
        let credited_generated = classified.iter().any(|entry| {
            entry.evidence.related_tests.iter().any(|related| {
                related
                    .file
                    .to_string_lossy()
                    .replace('\\', "/")
                    .ends_with("bindings.rs")
                    || related.test_name.contains("discounted_total_boundary")
            })
        });
        if credited_generated {
            return Err(
                "generated src/bindings.rs must not supply related-test grip after the skip".into(),
            );
        }
        let _ = std::fs::remove_dir_all(&root);
        Ok(())
    }

    #[test]
    fn unreadable_path_refusal_names_the_path_not_a_pass_wide_failure() -> Result<(), String> {
        use crate::analysis_outcome::{
            AnalysisLimitationKind, AnalysisRecovery, AnalysisRecoveryKind, AnalysisStage,
        };
        let limitation = AnalysisLimitation::new(
            AnalysisLimitationKind::LanguageScopeUnsupported,
            AnalysisStage::LanguageAdapter,
            AnalysisRecovery::new(AnalysisRecoveryKind::Retry, "Restore read access.")?,
        )
        .with_path("src/locked")?;
        let refusal = refuse_failed_evidence(&[limitation], "repo badge")
            .err()
            .ok_or("a limitation must refuse")?;
        assert!(
            refusal.contains("unreadable path `src/locked`"),
            "{refusal}"
        );
        assert!(!refusal.contains("pass-wide"), "{refusal}");
        Ok(())
    }
}

#[cfg(all(test, feature = "lang-rust"))]
#[path = "file_guidance_inventory_tests.rs"]
mod file_guidance_inventory_tests;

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
    FileFactStoreStage, FilesContentHashBuilder, PortableKeyInputs, RepoCorpusFingerprintCache,
    RepoSeamCacheKey, RepoSeamFactCache, WorkspaceKeyContext, claim_base_untrusted_reason_emission,
    classified_seam_cache_store_limit, corpus_fingerprint,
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
use super::workspace::ProviderPass;
use crate::analysis::cancellation;
use crate::analysis_outcome::AnalysisLimitation;
use crate::config::RiprConfig;
use std::cell::Cell;
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::time::{Duration, Instant};

pub(crate) const REPO_EXPOSURE_SEAM_LIMIT_ENV: &str = "RIPR_REPO_EXPOSURE_SEAM_LIMIT";

/// Default cap on the number of seams analyzed in a single full-repo
/// `repo-exposure-json` run. This prevents pathological 41-minute runs
/// on giant workspaces. Operators can opt out via `RIPR_REPO_EXPOSURE_SEAM_LIMIT=0`.
pub(crate) const DEFAULT_REPO_EXPOSURE_SEAM_LIMIT: usize = 10_000;

/// Largest repository a repair start widens the built-in seam cap to cover.
/// Past it the refusal stands, so the cap still bounds pathological monorepos.
pub(crate) const REPAIR_SEAM_CEILING: usize = 2 * DEFAULT_REPO_EXPOSURE_SEAM_LIMIT;

/// The one rule for lifting a seam cut when repair judges an inventory: only a
/// built-in default cut of a repository within [`REPAIR_SEAM_CEILING`] widens
/// (to its exact total, when every Rust file was admitted). An explicit
/// `RIPR_REPO_EXPOSURE_SEAM_LIMIT` is the operator's choice and never widens.
pub(crate) fn repair_widens_cut(source: &SeamLimitSource, total: usize) -> bool {
    *source == SeamLimitSource::Default && total <= REPAIR_SEAM_CEILING
}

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

/// While true, canonical snapshot materialization bypasses the pilot inventory
/// cap, repo-exposure seam cap, and pilot seam budget (#18668).
static CANONICAL_SNAPSHOT_UNBOUNDED: AtomicBool = AtomicBool::new(false);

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

/// Unbounded seam limits for `ripr pilot` snapshot materialization used by
/// `ripr pr-evidence --canonical-delta` (#18668). Matches
/// `RIPR_REPO_EXPOSURE_SEAM_LIMIT=0` and `RIPR_PILOT_SEAM_BUDGET=0` without
/// inheriting the interactive pilot defaults or an explicit operator budget.
#[must_use = "canonical snapshot unbounded seam limits last only while the guard is held"]
pub(crate) struct PilotCanonicalSnapshotSeamLimits {
    previous_inventory_default: usize,
    _exclusive: std::sync::MutexGuard<'static, ()>,
}

impl PilotCanonicalSnapshotSeamLimits {
    pub(crate) fn enter() -> Result<Self, String> {
        let exclusive = PILOT_CAP_LOCK
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        // Validate configured limits before the inventory walk, same as pilot.
        let _ = pilot_seam_budget()?;
        let _ = seam_limit_from_env(
            REPO_EXPOSURE_SEAM_LIMIT_ENV,
            DEFAULT_REPO_EXPOSURE_SEAM_LIMIT,
            std::env::var(REPO_EXPOSURE_SEAM_LIMIT_ENV),
        )?;
        let previous_inventory_default = PILOT_INVENTORY_DEFAULT.swap(0, Ordering::Relaxed);
        CANONICAL_SNAPSHOT_UNBOUNDED.store(true, Ordering::SeqCst);
        Ok(Self {
            previous_inventory_default,
            _exclusive: exclusive,
        })
    }
}

impl Drop for PilotCanonicalSnapshotSeamLimits {
    fn drop(&mut self) {
        CANONICAL_SNAPSHOT_UNBOUNDED.store(false, Ordering::SeqCst);
        PILOT_INVENTORY_DEFAULT.store(self.previous_inventory_default, Ordering::Relaxed);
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
    let context = production_role_context(root, config, rust_files.iter().map(PathBuf::as_path));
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

pub(crate) fn seam_facts_cache_miss_message() -> &'static str {
    "ripr: no usable cache entry for this workspace state; running the full classified walk"
}

/// Set once by an invocation that already announced the full-repo audit path
/// (`ripr check --format repo-*`, #4945). Only those runs print the miss
/// notice: the same inventory also backs `agent stub`, `continue`, `pilot` and
/// the editor, whose stderr contracts (and `RIPR_QUIET`) must not change.
static ANNOUNCE_CACHE_MISS: AtomicBool = AtomicBool::new(false);

pub(crate) fn announce_seam_facts_cache_misses() {
    ANNOUNCE_CACHE_MISS.store(true, Ordering::Relaxed);
}

fn disclose_seam_facts_cache_miss() {
    if ANNOUNCE_CACHE_MISS.load(Ordering::Relaxed) {
        eprintln!("{}", seam_facts_cache_miss_message());
    }
}

/// #13340: code before the fix could store a failed (fail-closed) walk under
/// the current schema and key. Such an entry is a transient fault, not the
/// answer for its inputs, so a loaded entry carrying the stand-in is a miss and
/// the walk recomputes (and overwrites it). Only the full classified family
/// Evidence withdrawn because the tree moved during the pass (#4292) is the
/// same kind of one-run fact, so an entry holding it is a miss too.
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
            if seams.iter().any(|seam| {
                test_grip_evidence::is_incomplete_stand_in(&seam.evidence)
                    || test_grip_evidence::is_currentness_withdrawn(&seam.evidence)
            }) =>
        {
            CacheLoad::Miss
        }
        other => other,
    }
}

/// #20863: the claim that nothing calls a function also rests on files that
/// discovery skips, and no cache key covers those. An entry whose claim such a
/// file now contradicts is a miss, and the walk recomputes it.
fn reject_outdated_uncalled_claim(
    root: &Path,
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
        CacheLoad::Hit((seams, ..)) if uncalled_claim_is_outdated(root, &seams) => CacheLoad::Miss,
        other => other,
    }
}

/// Whether a stored seam says that nothing calls its function while a file
/// discovery skips names that function. The files are read only when a seam
/// makes the claim.
fn uncalled_claim_is_outdated(root: &Path, seams: &[ClassifiedSeam]) -> bool {
    let owners: std::collections::BTreeSet<(&str, &Path)> = seams
        .iter()
        .filter(|seam| seam.evidence.owner_is_uncalled_value())
        .map(|seam| (seam.seam.owner(), seam.seam.file()))
        .collect();
    let owners: Vec<(&str, &Path)> = owners.into_iter().collect();
    super::classify::skipped_source_names_any(&owners, root)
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
    /// The checkout-path independent workspace identity (#10166), captured
    /// beside `corpus_key` when that key's inputs were read, so a manifest
    /// edit during the run cannot make it describe a newer tree than the one
    /// analyzed. `None` when the tree cannot be described by itself or no key
    /// exists. Never recomputed by a later writer.
    pub(crate) portable_workspace_identity: Option<String>,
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
    /// Every Rust file read by the lexical fallback: the declined files and
    /// the files with a syntax error. They emit no seams, so a zero count over
    /// them is not a clean result (#20380).
    pub(crate) lexical_fallback_files: Vec<PathBuf>,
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
                // A changed input (#20747) is retried, and its detail names
                // the file; a failed warm has no known cause file.
                None if limitation.recovery.kind
                    == crate::analysis_outcome::AnalysisRecoveryKind::Retry =>
                {
                    "pass-wide".to_owned()
                }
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

/// A repair start scoped to the seams a change can touch (#17045).
#[derive(Debug)]
pub(crate) struct ScopedRepairInventory {
    /// The classified seams `keep` selected, in inventory order.
    pub(crate) classified: Vec<ClassifiedSeam>,
    /// Every seam the repository holds, examined or not.
    pub(crate) total_seams: usize,
    pub(crate) limit_info: Option<SeamLimitInfo>,
    pub(crate) evidence_limitations: Vec<AnalysisLimitation>,
}

impl ScopedRepairInventory {
    /// Same fail-closed refusal as [`ClassifiedSeamsReport`].
    pub(crate) fn require_complete_evidence(&self, consumer: &str) -> Result<(), String> {
        refuse_failed_evidence(&self.evidence_limitations, consumer)
    }
}

/// The repair inventory with evidence and classification only for the seams
/// `keep` selects. Discovery still counts every seam, so the seam-limit fact,
/// the widening rule and the total are those of the whole-repository walk; a
/// cut inventory classifies nothing, because its caller refuses it anyway.
/// Each seam's evidence is independent of the others, so a kept seam reads
/// exactly as it does in the whole-repository pass.
pub(crate) fn inventory_repair_scoped_seams_report(
    root: &Path,
    config: &RiprConfig,
    ceiling: usize,
    keep: &dyn Fn(&RepoSeam) -> bool,
) -> Result<ScopedRepairInventory, String> {
    let limit_and_source = repo_exposure_seam_limit()?;
    let prepared = prepare_diff_scoped_classified_workspace(root, config, None)?;
    let index = &prepared.cached.index;
    let ceiling = Some(ceiling)
        .filter(|ceiling| {
            matches!(&limit_and_source, Some((limit, SeamLimitSource::Default)) if limit < ceiling)
        })
        .filter(|_| rust_index::declined_rust_files(index).is_empty());
    let limit = limit_and_source.as_ref().map(|(limit, _)| *limit);
    let (bounded, shared_context) = inventory_seams_from_index_bounded_with_context(
        PrimeEvidenceTables::No,
        &prepared.production_files,
        index,
        ceiling.or(limit),
    )?;
    cancellation::checkpoint()?;
    let total_seams = bounded.total_unique;
    let cap = ceiling.or(limit);
    let limit_info = limit_and_source.and_then(|(limit, source)| {
        cap.filter(|cap| total_seams > *cap).map(|_| SeamLimitInfo {
            analyzed: bounded.seams.len().min(limit),
            total: total_seams,
            source,
        })
    });
    if limit_info.is_some() {
        return Ok(ScopedRepairInventory {
            classified: Vec::new(),
            total_seams,
            limit_info,
            evidence_limitations: Vec::new(),
        });
    }
    let kept = bounded
        .seams
        .into_iter()
        .filter(|seam| keep(seam))
        .collect::<Vec<_>>();
    let (evidence, evidence_limitations) =
        test_grip_evidence::evidence_for_seams_reporting_failure_with_shared_context(
            &kept,
            index,
            shared_context,
        )?;
    cancellation::checkpoint()?;
    // A subset of the workspace, so the witness input is a partial index.
    let classified =
        classify_seams_owned_retaining(kept, evidence, super::witness::repo_adapter_input(true));
    cancellation::checkpoint()?;
    Ok(ScopedRepairInventory {
        classified,
        total_seams,
        limit_info: None,
        evidence_limitations,
    })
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
    // Only pilot supplies changed paths here. Other inventory clients have no
    // cold-file admission limit, including the independent diff-scoped check.
    let cold_file_limit = if changed_paths.is_some() {
        const CONTROL: &str = "RIPR_PILOT_MAX_COLD_FILES";
        super::language::positive_limit_from_env(CONTROL, usize::MAX, std::env::var(CONTROL))?
    } else {
        usize::MAX
    };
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
    let load = |key: &RepoSeamCacheKey| -> Result<_, String> {
        let started = Instant::now();
        let ordinary = reject_outdated_uncalled_claim(
            root,
            reject_stand_in_entry(cache.load_classified_seams_with_fallback(key)?),
        );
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
                _ => return Ok((None, ordinary)),
            }
            let widened = repair_key(key, ceiling);
            let loaded = reject_outdated_uncalled_claim(
                root,
                reject_stand_in_entry(cache.load_classified_seams_with_fallback(&widened)?),
            );
            return Ok((Some(widened), loaded));
        }
        Ok((None, ordinary))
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
    if let Some((key, portable_inputs)) =
        fingerprint_cached_key_and_portable_inputs(root, &inputs, fingerprint.as_deref())
    {
        trace_latency_phase(
            "collect_workspace_state",
            "fingerprint",
            collect_started.elapsed(),
        );
        let cache_started = Instant::now();
        let (widened_key, loaded) = load(&key)?;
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
                    // No analysis runs between this key and the hit, so
                    // folding here describes the bytes the key hashed (#10166).
                    portable_workspace_identity: portable_inputs.fold(root),
                    analyzed_production_files,
                    diff_bound_corpus,
                    limit_info: cached_limit_info.map(SeamLimitInfo::from),
                    skipped_generated,
                    naming_only_skips,
                    declined_rust_files: rust_index::declined_rust_files_at(
                        root,
                        &lexical_fallback_files,
                    ),
                    lexical_fallback_files,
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
    // Above the cold-build budget, hash the selected inputs and try their
    // exact classified result before refusing. Never enter the fused index
    // build just to discover that the current bytes fit an existing key.
    let selected_files = rust_files.len();
    let fingerprint_miss_gated =
        fingerprint_miss_key.is_some() && selected_files <= cold_file_limit;
    let (state, prebuilt_index) = if fingerprint_miss_gated {
        let mut state = workspace_state_from_paths(root, inputs, rust_files);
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
        let state = match collect_workspace_state_from_files(root, inputs, rust_files) {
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
    let (key, portable_inputs) = state.cache_key_and_portable_inputs();
    // Folded beside the key, before the classification walk, so every read
    // behind the identity (including the in-root `.cargo/config*` and
    // `rust-toolchain*` bytes) precedes the analysis it describes (#10166).
    let portable_workspace_identity = portable_inputs.fold(root);
    let pre_read_fingerprint = fingerprint.clone();
    store_corpus_fingerprint_mapping(&state, fingerprint, &key, family_store_failures)?;
    // NOTE: the seam-limit key is baked into `key.filename()`, so a capped run
    // and an unbounded run never share a cache file — no fast-path bypass needed.
    let cache_started = Instant::now();
    trace_latency_phase(
        "cache_load",
        &format!("start_files_{}", state.files.len()),
        Duration::ZERO,
    );
    // The fingerprint fast path already missed under this exact key, so
    // reloading cannot hit; disclose that known miss once (#12505). Any
    // other key (no mapping, or the corpus moved during the build) still
    // gets its authoritative load.
    if fingerprint_miss_key.as_ref() == Some(&key) {
        trace_latency_phase("cache_load", "miss", cache_started.elapsed());
        disclose_seam_facts_cache_miss();
    } else {
        // The content-hash path (always used on Windows) must apply the
        // same ordinary-versus-widened selection and trust checks.
        let (widened_key, loaded) = load(&key)?;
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
                    portable_workspace_identity,
                    analyzed_production_files,
                    diff_bound_corpus,
                    limit_info: cached_limit_info.map(SeamLimitInfo::from),
                    skipped_generated,
                    naming_only_skips,
                    declined_rust_files: rust_index::declined_rust_files_at(
                        root,
                        &lexical_fallback_files,
                    ),
                    lexical_fallback_files,
                    evidence_limitations: unreadable_limitations,
                });
            }
            CacheLoad::Miss => {
                trace_latency_phase("cache_load", "miss", cache_started.elapsed());
                disclose_seam_facts_cache_miss();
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
    if selected_files > cold_file_limit {
        return Err(format!(
            "pilot_cold_inventory_refused: {selected_files} selected Rust files exceed the cold inventory limit of {cold_file_limit}; no usable classified cache entry. Unset RIPR_PILOT_MAX_COLD_FILES to attempt the full inventory."
        ));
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
            limit_and_source.clone(),
            repair_ceiling,
        ) {
            Ok(pair) => {
                trace_latency_phase("cold_compute", "ok", compute_started.elapsed());
                pair
            }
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
    // Best-effort write: a write failure does not fail analysis. The
    // result is already in memory; the next run just sees a miss again.
    // Persist the limit_info so a warm-path load returns the correct run_status.
    let cached_limit_info: Option<CachedSeamLimitInfo> = limit_info.as_ref().map(Into::into);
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
    // #13340: a walk whose shared-table warm panicked answered every seam with
    // the fail-closed stand-in. That is one run's transient fault, not a
    // property of the inputs the key names, so it is never stored: the next
    // run recomputes instead of replaying the stand-in as the cached result.
    //
    // The evidence pass reads the tree again after the hashing read (target
    // digests, filesystem currentness), so an edit during the walk can shape
    // the result while the key still names the bytes hashed before it. Such a
    // result answers neither tree: store it only when the corpus still reads
    // as hashed and no evidence was withdrawn for currentness; otherwise the
    // next stable run recomputes instead of replaying this run's timing.
    #[cfg(test)]
    between_passes::run_before_store(root);
    let store_status = if !evidence_limitations.is_empty() {
        "skipped_evidence_incomplete".to_owned()
    } else if classified
        .iter()
        .any(|seam| test_grip_evidence::is_currentness_withdrawn(&seam.evidence))
        || !state.corpus_still_reads_as_hashed(pre_read_fingerprint.as_deref())?
    {
        "skipped_corpus_changed".to_owned()
    } else {
        match cache.store_classified_seams_with_limit_and_fallback(
            &key,
            &classified,
            cached_limit_info.as_ref(),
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
                eprintln!("ripr: repo seam cache store ignored ({reason})");
                let label = cache_store_status_label(&reason);
                family_store_failures.record_store_failure(
                    PathBuf::from(CLASSIFIED_SEAM_STORE_FAILURE_PATH),
                    FileFactStoreError {
                        stage: FileFactStoreStage::ClassifiedSeamStore,
                        message: reason,
                    },
                );
                label
            }
        }
    };
    trace_latency_phase("cache_store", &store_status, store_started.elapsed());
    // The compact-classified family is not derived or published here. The
    // repo-exposure summary was its last production reader, and since #18294
    // the summary reads this complete classified report instead. Deriving it
    // re-walked every seam's evidence (143 s of a 381 s cold run on a 912
    // file workspace) for an entry no run reads (#19043).
    trace_latency_phase("total", "computed", total_started.elapsed());
    Ok(ClassifiedSeamsReport {
        classified,
        // The key names the corpus inputs (provenance stamping), not this
        // result, and no consumer replays a result by it, so a failed-closed
        // walk keeps it even though its result was not stored (#13340).
        portable_workspace_identity: portable_workspace_identity.filter(|_| key.is_reusable()),
        corpus_key: key.is_reusable().then_some(key),
        analyzed_production_files,
        diff_bound_corpus,
        limit_info,
        skipped_generated,
        naming_only_skips,
        declined_rust_files: rust_index::declined_rust_files_at(root, &lexical_fallback_files),
        lexical_fallback_files,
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
        cancellation::checkpoint()?;
        key.require_reusable()?;
        return Ok(key);
    }
    let state = collect_workspace_state_from_files(root, inputs, corpus.analyzable)?;
    let key = state.cache_key();
    key.require_reusable()?;
    // This key-only entry point has no receipt channel; the failure still
    // reaches the ordinary stderr sentence inside the store helper.
    store_corpus_fingerprint_mapping(
        &state,
        corpus.fingerprint,
        &key,
        &mut FileFactCacheStats::zero_work(),
    )?;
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
    let uncached_context =
        production_role_context(root, config, rust_files.iter().map(PathBuf::as_path));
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

/// Classified seams, the seam-limit fact, lexical-fallback files, and the
/// evidence pass's limitations (#13340): a non-empty list means it failed
/// closed, so the result is not stored.
type ClassifiedSeamInventory = (
    Vec<ClassifiedSeam>,
    Option<SeamLimitInfo>,
    Vec<PathBuf>,
    Vec<AnalysisLimitation>,
);

fn inventory_classified_seams_from_state_with_config(
    state: &OwnedWorkspaceState,
    mut cached: super::facts::CachedRustIndex,
    index_build: Duration,
    config: &RiprConfig,
    production_files: &[PathBuf],
    limit_and_source: Option<(usize, SeamLimitSource)>,
    repair_ceiling: Option<usize>,
) -> Result<ClassifiedSeamInventory, String> {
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
        PrimeEvidenceTables::No,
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
    let (evidence, evidence_limitations) =
        test_grip_evidence::evidence_for_seams_reporting_failure_with_shared_context(
            &seams,
            &cached.index,
            shared_context,
        )?;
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

impl PreparedDiffScopedClassifiedWorkspace {
    /// A file widens the inventory. Credit for an explicitly owned record
    /// still needs the named symbol or a production caller of that symbol.
    pub(crate) fn gap_owner_filter<'a>(
        &'a self,
        file: &'a Path,
        owner: Option<&'a str>,
    ) -> impl Fn(&RepoSeam) -> bool + 'a {
        let index = &self.cached.index;
        let calls = super::classify::TargetedCallSyntax::new(index);
        let owner = owner.map(|name| name.replace('\\', "/"));
        let anchored = owner.as_deref().and_then(|name| {
            let facts = rust_index::find_file_facts(index, file)?;
            let mut matches = facts.functions.iter().filter(|f| {
                f.id.0.replace('\\', "/") == name
                    || f.name == name
                    || name.strip_prefix("crate::").is_some_and(|path| {
                        path.rsplit("::").next() == Some(f.name.as_str())
                            && super::classify::root_library_item_module_path(index, f).is_some_and(
                                |mut module| {
                                    module.push(f.name.clone());
                                    module.join("::") == path
                                },
                            )
                    })
            });
            let first = matches.next()?;
            matches.next().is_none().then_some(first)
        });
        move |seam| {
            let Some(name) = owner.as_deref() else {
                return true;
            };
            if seam.owner() == name && inventory_scope_key(seam.file()) == inventory_scope_key(file)
            {
                return true;
            }
            let Some(anchored) = anchored else {
                return false;
            };
            if seam.owner() == anchored.id.0.replace('\\', "/") {
                return true;
            }
            rust_index::find_file_facts(index, seam.file()).is_some_and(|facts| {
                facts.functions.iter().any(|caller| {
                    caller.id.0.replace('\\', "/") == seam.owner()
                        && caller.calls.iter().any(|call| call.name == anchored.name)
                        && super::classify::gap_caller_reaches_owner(
                            index, anchored, caller, &calls,
                        )
                })
            })
        }
    }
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
    let mut state =
        workspace_state_from_paths(root, workspace_key_inputs(root, config), rust_files);
    let (mut cached, changed_test_unreached) = state
        .build_index_single_pass_keeping(config, Some(changed_test))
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
    if changed_test_unreached {
        return Err(selector_limitation(
            CHANGED_TEST_OWNER_UNRESOLVED,
            format!(
                "targeted rerun changed test `{changed_test}` is in a file whose tests a default `cargo test` does not run"
            ),
            selected_tests.len(),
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
    let context = layout_role_context(root, config, rust_files.iter().map(PathBuf::as_path));
    // A manifest-side library needs source reads to count its production files.
    if !context.manifest_side_files.is_empty() {
        return Ok(NoImpactOutcome::Declined(
            NoImpactFallbackReason::UnsupportedOrUnprovenChangeIdentity,
        ));
    }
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
    let workspace_cache_key = workspace_key_inputs(root, config).cache_key(files_content_hash);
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
/// Untracked routed Rust paths that are build scripts or repository
/// automation (#21746): neither the default diff nor pilot's ranking sees
/// them until `git add -N`, but `ripr check --worktree` names them.
pub(crate) fn untracked_diff_only_rust_files(
    root: &Path,
    config: &RiprConfig,
    git_timeout: Option<std::time::Duration>,
) -> Result<Vec<(PathBuf, workspace::DiffOnlySource)>, crate::core_error::CoreError> {
    let (untracked, _) =
        super::committed_source::untracked_and_ignored_routed_paths(root, git_timeout)?;
    let paths = untracked.into_iter().map(PathBuf::from).collect::<Vec<_>>();
    Ok(diff_only_rust_files(root, config, &paths))
}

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
        layout_role_context(root, config, candidates.iter().map(|path| path.as_path()));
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
    /// Time the caller keeps back when the second stage may stop early
    /// (#12940). `None` (the default) runs the second stage under the
    /// caller's own deadline, so an expiry there stops the whole attempt.
    /// `Some(reserve)` runs it on a sub-budget that ends `reserve` (at most a
    /// fifth of the time left) before the caller's deadline; when only that sub-budget runs out, the stage stops,
    /// [`Self::second_stage_stopped`] is called, and the inventory returns.
    fn second_stage_reserve(&self) -> Option<Duration> {
        None
    }
    /// Called before the second stage, only when it may stop early.
    fn begin_second_stage(&mut self) {}
    /// The second stage ran out of its sub-budget with `pending` seams it
    /// would still have evaluated. The consumer must not present anything it
    /// observed in the second stage as part of a complete selection.
    fn second_stage_stopped(&mut self, _pending: usize) {}
    /// The diff this consumer's changed-line seams are read against
    /// (#20561). `None` (the default) reads every seam from the head source
    /// alone.
    fn changed_line_reading(&self) -> Option<Arc<test_grip_evidence::ChangedLineReading>> {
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
    let mut pass = test_grip_evidence::EvidencePass::with_shared_context(index, shared_context);
    if let Some(reading) = consumer.changed_line_reading() {
        pass.read_changed_lines(reading);
    }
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
    let mut evaluated = classify_evidence_windows(
        seams,
        &first,
        &pass,
        consumer,
        window_size,
        &StageProgress::default(),
    )?;
    if consumer.first_stage_sufficient() {
        #[cfg(test)]
        evaluation_probe::record_sufficient_return();
        trace_latency_phase(
            "evidence_for_seams",
            "review_scope_first_stage_sufficient",
            Duration::ZERO,
        );
        return Ok((evaluated, rest.len(), pass.limitations()?));
    }
    let caller = cancellation::current_token();
    // The reserve is capped at a fifth of what is left, so a short caller
    // budget still gives the second stage most of its time.
    let sub_budget = consumer.second_stage_reserve().and_then(|reserve| {
        let caller = caller.as_ref()?;
        let left = caller.remaining_budget()?;
        caller.sub_budget(reserve.min(left / 5))
    });
    let Some(sub_budget) = sub_budget else {
        let second = run_second_stage(
            seams,
            rest,
            &pass,
            consumer,
            window_size,
            &StageProgress::default(),
        )?;
        evaluated = evaluated
            .checked_add(second)
            .ok_or("review evidence evaluation count overflow")?;
        return finish_evidence_pass(&pass, evaluated);
    };
    consumer.begin_second_stage();
    let progress = StageProgress {
        pending: Cell::new(rest.len()),
        evaluated: Cell::new(0),
    };
    let second = cancellation::with_token(&sub_budget, || {
        run_second_stage(seams, rest, &pass, consumer, window_size, &progress)
    });
    match second {
        Ok(second) => {
            evaluated = evaluated
                .checked_add(second)
                .ok_or("review evidence evaluation count overflow")?;
        }
        Err(error) => {
            // Only the sub-budget's own expiry is a stop. A caller abort or
            // expiry, or an ordinary failure, ends the attempt as before; the
            // caller's checkpoint hands its abort to this work as observed.
            cancellation::checkpoint()?;
            if sub_budget.observed_abort()
                != Some(cancellation::AnalysisAbortKind::DeadlineExceeded)
            {
                return Err(error);
            }
            evaluated = evaluated
                .checked_add(progress.evaluated.get())
                .ok_or("review evidence evaluation count overflow")?;
            // With nothing pending, every kept seam was observed before the
            // expiry was seen: the stage is complete and its selection stands.
            let pending = progress.pending.get();
            if pending > 0 {
                trace_latency_phase(
                    "evidence_for_seams",
                    &format!("second_stage_stopped_pending_{pending}"),
                    Duration::ZERO,
                );
                consumer.second_stage_stopped(pending);
            }
        }
    }
    finish_evidence_pass(&pass, evaluated)
}

/// The terminal filesystem recapture (#4292) and caller checkpoint shared by
/// every second-stage exit, including a budget stop (#12940): evidence
/// observed before the stop is still checked against a changing workspace.
fn finish_evidence_pass(
    pass: &test_grip_evidence::EvidencePass<'_>,
    evaluated: usize,
) -> Result<(usize, usize, Vec<AnalysisLimitation>), String> {
    #[cfg(test)]
    evaluation_probe::before_outer_guard(pass.tracked_path_count());
    if !pass.finalize_filesystem_currentness() {
        return Err(
            "filesystem generation changed during evidence pass; no complete guidance is available; re-run once the workspace stops changing"
                .into(),
        );
    }
    cancellation::checkpoint()?;
    Ok((evaluated, 0, pass.limitations()?))
}

/// Seams a stage still has to evaluate and has evaluated, kept current per
/// window so a stopped stage can report them (#12940).
#[derive(Default)]
struct StageProgress {
    pending: Cell<usize>,
    evaluated: Cell<usize>,
}

/// Narrows (when the consumer scopes it) and evaluates the second stage.
fn run_second_stage(
    seams: &[RepoSeam],
    mut rest: Vec<usize>,
    pass: &test_grip_evidence::EvidencePass<'_>,
    consumer: &mut dyn ScopedEvidenceConsumer,
    window_size: usize,
    progress: &StageProgress,
) -> Result<usize, String> {
    // Skipped seams are not counted as unevaluated: the consumer proved it
    // would discard them, so no scoped result can depend on them.
    if let Some(scope) = consumer.second_stage_scope() {
        rest = narrow_second_stage(seams, rest, pass, &scope)?;
    }
    progress.pending.set(rest.len());
    classify_evidence_windows(seams, &rest, pass, consumer, window_size, progress)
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

/// Wraps a stage's consumer and measures live payloads at the boundaries:
/// records the evidence pass has issued since the stage began and the
/// consumer has not yet observed, plus the consumer's retained set. A caller
/// that buffers windows between `evidence_for` and `observe` shows up here
/// whatever its own bookkeeping says (#4292).
struct LivePayloadMeter<'a, 'p> {
    pass: &'a test_grip_evidence::EvidencePass<'p>,
    inner: &'a mut dyn ScopedEvidenceConsumer,
    issued_at_start: usize,
    observed: usize,
    peak: usize,
}

impl<'a, 'p> LivePayloadMeter<'a, 'p> {
    fn begin(
        pass: &'a test_grip_evidence::EvidencePass<'p>,
        inner: &'a mut dyn ScopedEvidenceConsumer,
    ) -> Self {
        let peak = inner.retained_payloads();
        Self {
            issued_at_start: pass.issued_evidence(),
            pass,
            inner,
            observed: 0,
            peak,
        }
    }

    fn sample(&mut self) {
        let issued = self
            .pass
            .issued_evidence()
            .saturating_sub(self.issued_at_start);
        let outstanding = issued.saturating_sub(self.observed);
        self.peak = self
            .peak
            .max(outstanding.saturating_add(self.inner.retained_payloads()));
    }

    fn observe(&mut self, ordinal: usize, entry: ClassifiedSeam) -> Result<(), String> {
        self.sample();
        self.inner.observe(ordinal, entry)?;
        self.observed = self.observed.saturating_add(1);
        self.sample();
        Ok(())
    }

    fn retained_payloads(&self) -> usize {
        self.inner.retained_payloads()
    }

    fn finish(mut self) -> usize {
        self.sample();
        self.peak
    }
}

fn classify_evidence_windows(
    seams: &[RepoSeam],
    ordinals: &[usize],
    pass: &test_grip_evidence::EvidencePass<'_>,
    consumer: &mut dyn ScopedEvidenceConsumer,
    window_size: usize,
    progress: &StageProgress,
) -> Result<usize, String> {
    // Each window is classified and handed to the consumer before the next one
    // is built, so live payloads stay within one window plus the consumer's
    // retained set. Observations are provisional: the pass recaptures every
    // admitted path below before this stage returns, and on a changed
    // generation the error discards the consumer, so no complete guidance
    // (nor the first-stage sufficiency or narrowing decision) can rest on a
    // stale window (#4292). A second stage stopped by its own budget skips
    // this recapture; `finish_evidence_pass` then recaptures before the
    // partial selection is returned (#12940).
    let mut evaluated = 0usize;
    let mut consumer = LivePayloadMeter::begin(pass, consumer);
    for window in ordinals.chunks(window_size) {
        cancellation::checkpoint()?;
        // #20561: a seam the review's diff reads at another boundary than
        // the head source spells is evaluated as read, so its evidence, its
        // class and its required boundary come from that one reading. The
        // entry keeps the changed line's own text.
        let window_seams = window
            .iter()
            .map(|ordinal| {
                let seam = &seams[*ordinal];
                pass.seam_read_against_diff(seam)
                    .unwrap_or_else(|| seam.clone())
            })
            .collect::<Vec<_>>();
        let evidence = pass.evidence_for(&window_seams);
        pass.clear_window_memos();
        cancellation::checkpoint()?;
        let window_seams = window_seams
            .into_iter()
            .zip(window)
            .map(|(seam, ordinal)| seam.spelled_as(&seams[*ordinal]))
            .collect();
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
            #[cfg(test)]
            evaluation_probe::after_observe();
        }
        evaluated = evaluated
            .checked_add(window.len())
            .ok_or("review evidence evaluation count overflow")?;
        progress
            .pending
            .set(progress.pending.get().saturating_sub(window.len()));
        progress.evaluated.set(evaluated);
        trace_latency_phase(
            super::latency_phase_status::REVIEW_EVIDENCE_WINDOW_PHASE,
            &super::latency_phase_status::review_evidence_window_evaluated_status(
                evaluated,
                window.len(),
                consumer.retained_payloads(),
            ),
            Duration::ZERO,
        );
        // No partially completed window can cross the caller's cancellation
        // boundary as a complete aggregate, even after its payloads were moved.
        cancellation::checkpoint()?;
    }
    // Its own phase: `review_evidence_window` lines report evaluated and
    // retained counts, and readers of that phase parse every line for them.
    // The peak is measured at the producer/consumer boundary (see
    // `LivePayloadMeter`), not from this loop's window counts, so buffering
    // windows anywhere between the two raises it (#4292).
    let peak_live = consumer.finish();
    trace_latency_phase(
        "review_evidence_live",
        &format!("peak_live_payloads_{peak_live}_width_{window_size}"),
        Duration::ZERO,
    );
    #[cfg(test)]
    evaluation_probe::before_stage_recapture(pass.tracked_path_count());
    if !pass.finalize_filesystem_currentness() {
        return Err(
            "filesystem generation changed during evidence pass; no complete guidance is available; re-run once the workspace stops changing"
                .into(),
        );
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

/// The identity a shared complete-scope preparation is reused under: the
/// root, the workspace key (corpus bytes, configuration, providers) and the
/// build mode.
#[derive(PartialEq, Eq)]
struct SharedPreparationKey {
    root: PathBuf,
    workspace: super::seam_cache::RepoSeamCacheKey,
    single_pass: bool,
}

/// An open sharing scope: `None` until its first complete-scope lookup
/// prepares a workspace.
type SharedPreparationSlot = Option<(
    SharedPreparationKey,
    Rc<PreparedDiffScopedClassifiedWorkspace>,
)>;

thread_local! {
    /// `Some` while [`with_shared_complete_preparation`] runs on this thread.
    static SHARED_COMPLETE_PREPARATION: std::cell::RefCell<Option<SharedPreparationSlot>> =
        const { std::cell::RefCell::new(None) };
}

/// Run `body` with one complete-workspace preparation shared by every
/// complete-scope inventory it requests on this thread (the `--at` entry,
/// stub-choice and file-guidance lookups). Each of those lookups otherwise
/// rebuilt the whole-workspace index and evidence memos for the same corpus:
/// on a large workspace a `check` with stub routes paid that build once per
/// lookup. A lookup reuses the preparation only when its root, workspace key
/// and build mode equal the stored one, so it evaluates against the same
/// immutable index it would have built; the shared index's own memos are
/// pure in their keys, as in the multi-scope rerun (#3862). The preparation
/// is dropped when `body` returns. A nested call joins the open scope. The
/// indexes the lookups build overlap, so their per-source syntax products are
/// kept for the pass too (#20592).
pub(crate) fn with_shared_complete_preparation<T>(body: impl FnOnce() -> T) -> T {
    // The lookups also ask Git about the same cache folder (#21212).
    let body = || crate::analysis::seam_cache::with_one_answer_per_cache_base(body);
    struct Close;
    impl Drop for Close {
        fn drop(&mut self) {
            SHARED_COMPLETE_PREPARATION.with(|slot| slot.borrow_mut().take());
        }
    }
    let opened = SHARED_COMPLETE_PREPARATION.with(|slot| {
        let mut slot = slot.borrow_mut();
        let opened = slot.is_none();
        if opened {
            *slot = Some(None);
        }
        opened
    });
    // `then`, not `then_some`: an eagerly built guard for a nested call would
    // be dropped at once and clear the outer scope's preparation.
    let _close = opened.then(|| Close);
    let _syntax_memo = crate::analysis::syntax::run_memo::enter();
    body()
}

fn shared_complete_preparation(
    key: &SharedPreparationKey,
) -> Option<Rc<PreparedDiffScopedClassifiedWorkspace>> {
    SHARED_COMPLETE_PREPARATION.with(|slot| {
        let slot = slot.borrow();
        let (stored, prepared) = slot.as_ref()?.as_ref()?;
        (stored == key).then(|| Rc::clone(prepared))
    })
}

/// Keep `prepared` for the open scope, replacing an earlier preparation (a
/// changed corpus or configuration makes that one unusable anyway).
fn store_shared_complete_preparation(
    key: SharedPreparationKey,
    prepared: &Rc<PreparedDiffScopedClassifiedWorkspace>,
) {
    SHARED_COMPLETE_PREPARATION.with(|slot| {
        if let Some(open) = slot.borrow_mut().as_mut() {
            *open = Some((key, Rc::clone(prepared)));
        }
    });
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
        workspace_state_from_paths(root, workspace_key_inputs(root, config), corpus.analyzable)
    } else {
        let rust_files = discover_analyzable_rust_corpus(root, config)?.analyzable;
        workspace_state_from_paths(root, workspace_key_inputs(root, config), rust_files)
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
    // The limit walk's grip context is for this same index, so the scoped
    // walk's field admission and the evidence pass below read it instead of
    // each building their own (#20591).
    let (repo_seam_limit, limit_walk_context) = if with_repo_seam_limit {
        // A changed production file means an evidence pass follows this
        // walk, so the walk's idle cores build the table that pass reads.
        let prime = if changed_file_set.is_empty() {
            PrimeEvidenceTables::No
        } else {
            PrimeEvidenceTables::Yes
        };
        let (limit, context) = repo_seam_limit_from_index(production_files, &cached.index, prime)?;
        (Some(limit), context)
    } else {
        (None, None)
    };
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
    let (seams, shared_context) = inventory_seams_from_index_checked_with_seed_context(
        &scoped_production_files,
        &cached.index,
        limit_walk_context,
    )?;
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
            collect_workspace_state_from_files(
                root,
                workspace_key_inputs(root, config),
                corpus.analyzable,
            )?
        } else {
            collect_workspace_state(root, config)?
        }
    } else if let Some(paths) = generated_context {
        let (corpus, _) = discover_analyzable_rust_corpus_for_changed_paths(root, config, paths)?;
        workspace_state_from_paths(root, workspace_key_inputs(root, config), corpus.analyzable)
    } else {
        let rust_files = discover_analyzable_rust_corpus(root, config)?.analyzable;
        workspace_state_from_paths(root, workspace_key_inputs(root, config), rust_files)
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
        && !uncalled_claim_is_outdated(root, &reused.classified)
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
        && !uncalled_claim_is_outdated(root, &persisted.classified)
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
    // A complete-scope lookup inside `with_shared_complete_preparation`
    // evaluates against the one preparation of this exact corpus key that
    // an earlier lookup in the same pass built, instead of rebuilding it.
    let share_key = reuse_identity
        .filter(|_| complete_scope_reuse.is_some())
        .and(workspace_cache_key.as_ref())
        .map(|key| SharedPreparationKey {
            root: root.to_path_buf(),
            workspace: key.clone(),
            single_pass: !reuse_requested,
        });
    let shared = share_key.as_ref().and_then(shared_complete_preparation);
    let (prepared, cache_stats, own_observation) = match shared {
        Some(prepared) => {
            // As for a reused result: the preparation is for the hashed
            // corpus; confirm it is still those bytes, and carry this
            // invocation's own observation of that corpus.
            state.verify_corpus_unchanged()?;
            trace_latency_phase(
                "diff_scoped_inventory",
                "shared_preparation_reused",
                Duration::ZERO,
            );
            (
                prepared,
                DiffScopedCacheStatsAttribution::Omit,
                Some(state.consumed.clone()),
            )
        }
        None => {
            let prepared = Rc::new(prepare_diff_scoped_classified_workspace_from_state(
                state,
                config,
                !reuse_requested,
            )?);
            if let Some(key) = share_key {
                store_shared_complete_preparation(key, &prepared);
            }
            (prepared, DiffScopedCacheStatsAttribution::Preparation, None)
        }
    };
    let mut inventory = evaluate_diff_scoped_classified_seams_from_prepared(
        &prepared,
        PreparedDiffScopedEvaluationInput {
            changed_files,
            changed_owner_names,
            absent_changed_files,
            with_repo_seam_limit,
            stages,
            consumer,
            cache_stats,
        },
    )?;
    if let Some(consumed) = own_observation {
        inventory.consumed_sources = consumed;
    }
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
#[path = "seam_inventory/diff_scoped_preparation_probe_tests.rs"]
pub(crate) mod diff_scoped_preparation_probe;

/// Test-only count of seams handed to evidence evaluation on this thread, so
/// a test can prove how many seams a scoped inventory actually evaluated.
#[cfg(test)]
#[path = "seam_inventory/evaluation_probe_tests.rs"]
pub(crate) mod evaluation_probe;

/// Whether a seam walk fills, on spare threads, the two whole-index memos
/// a small evidence pass after it would fill lazily: the grip context's
/// trait-reach table and the index's owner-side macro binding sites.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum PrimeEvidenceTables {
    /// A first-stage evidence pass over this walk's context follows, below
    /// the size at which the pass warms its tables itself.
    Yes,
    /// Nothing is filled ahead: no pass follows, or the pass that follows
    /// is a whole-inventory one that warms its tables before queuing seams.
    No,
}

/// The seam-limit fact of one index: the cut, if any, or the invalid
/// override's message.
type SeamLimitFact = Result<Option<SeamLimitInfo>, String>;

/// Retain an empty prefix while counting every distinct seam (#21684).
/// This is internal to the collector. A user setting of zero maps to
/// `None` (retain every seam) in `repo_exposure_seam_limit`.
const COUNT_ONLY: Option<usize> = Some(0);

/// Compute the seam-limit fact from the existing index without a repo-wide
/// classification pass. Use the full inventory's bounded walk, including
/// field admission, and report an invalid override as `Err`.
///
/// Also returns the grip context the walk's field admission built, when it
/// built one, so the caller's scoped walk and evidence pass over the same
/// index reuse it instead of building it again (#20591).
fn repo_seam_limit_from_index<'index>(
    production_files: &[PathBuf],
    index: &'index RustIndex,
    prime: PrimeEvidenceTables,
) -> Result<
    (
        SeamLimitFact,
        Option<test_grip_evidence::CompactGripContext<'index>>,
    ),
    String,
> {
    let limit_and_source = match repo_exposure_seam_limit() {
        Ok(limit) => limit,
        Err(error) => return Ok((Err(error), None)),
    };
    let (bounded, walk_context) = inventory_seams_from_index_bounded_with_context(
        prime,
        production_files,
        index,
        COUNT_ONLY,
    )?;
    let every_file_admitted = rust_index::declined_rust_files(index).is_empty();
    let limit_fact = limit_and_source.and_then(|(limit, source)| {
        // The consumer of this fact judges completeness the way `ripr repair`
        // does: a built-in default cut of a repository within the repair
        // ceiling is lifted to the exact total when every file was admitted
        // (`repair_widens_cut`). That verdict needs only the seam count this
        // walk already has, so it is decided here instead of by a second,
        // repo-wide classification whose seams were discarded.
        let widened = every_file_admitted && repair_widens_cut(&source, bounded.total_unique);
        crate::analysis::work_counts::record_repo_seam_limit_fact(
            bounded.total_unique,
            widened && bounded.total_unique > limit,
        );
        (bounded.total_unique > limit && !widened).then_some(SeamLimitInfo {
            // A cut means the full inventory fills exactly this many slots.
            analyzed: limit,
            total: bounded.total_unique,
            source,
        })
    });
    Ok((Ok(limit_fact), walk_context))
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
        if !pass.finalize_filesystem_currentness() {
            test_grip_evidence::EvidencePass::withdraw_target_bearing_evidence(&mut evidence);
        }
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
    if !pass.finalize_filesystem_currentness() {
        test_grip_evidence::EvidencePass::withdraw_target_bearing_evidence(&mut evidence);
    }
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
    if CANONICAL_SNAPSHOT_UNBOUNDED.load(Ordering::SeqCst) {
        return Ok(None);
    }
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
    if CANONICAL_SNAPSHOT_UNBOUNDED.load(Ordering::SeqCst) {
        return Ok(None);
    }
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

fn production_role_context<'a>(
    workspace_root: &Path,
    config: &RiprConfig,
    files: impl IntoIterator<Item = &'a Path>,
) -> workspace::SourceRoleContext {
    let mut context = layout_role_context(workspace_root, config, files);
    context.resolve_manifest_side_modules(workspace_root, &config.languages().rust);
    context
}

/// Manifest and configured roles, available without walking module declarations.
pub(crate) fn layout_role_context<'a>(
    workspace_root: &Path,
    config: &RiprConfig,
    files: impl IntoIterator<Item = &'a Path>,
) -> workspace::SourceRoleContext {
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
    collect_workspace_state_from_files(root, workspace_key_inputs(root, config), rust_files)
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
    inputs: WorkspaceKeyInputs,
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
        inputs,
    })
}

/// Path and key-context state without a hashing read (#6758). The content
/// hash and consumed-source observations are filled by
/// [`OwnedWorkspaceState::build_index_single_pass`].
fn workspace_state_from_paths(
    root: &Path,
    inputs: WorkspaceKeyInputs,
    rust_files: Vec<PathBuf>,
) -> OwnedWorkspaceState {
    let mut sorted_files = rust_files;
    sorted_files.sort();
    OwnedWorkspaceState {
        consumed: super::consumed_source::ConsumedRustSources::default(),
        workspace_root: root.to_path_buf(),
        files: sorted_files,
        files_content_hash: String::new(),
        inputs,
    }
}

/// Test-only counter for corpus content reads in
/// [`collect_workspace_state_from_files`] (#6758).
#[cfg(test)]
#[path = "seam_inventory/hash_pass_source_reads_tests.rs"]
pub(in crate::analysis) mod hash_pass_source_reads;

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
    providers: Arc<ProviderPass>,
    rust_config: crate::config::RustLanguageConfig,
    cfg_features: Option<String>,
    config_text: Option<String>,
    test_intent_text: Option<String>,
    suppressions_text: Option<String>,
}

fn workspace_key_inputs(root: &Path, config: &RiprConfig) -> WorkspaceKeyInputs {
    WorkspaceKeyInputs {
        providers: Arc::new(ProviderPass::new(root)),
        cfg_features: std::env::var("RIPR_CFG_FEATURES").ok(),
        rust_config: config.languages().rust.clone(),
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
    let key = inputs.cache_key(builder.finish());
    key.require_reusable()?;
    Ok((key, keys))
}

impl WorkspaceKeyInputs {
    fn cache_key(&self, files_content_hash: String) -> RepoSeamCacheKey {
        self.cache_key_and_portable_inputs(files_content_hash).0
    }

    /// The key and the in-tree values it computed (#10166), from one pass.
    fn cache_key_and_portable_inputs(
        &self,
        files_content_hash: String,
    ) -> (RepoSeamCacheKey, PortableKeyInputs) {
        WorkspaceKeyContext {
            rust_config: &self.rust_config,
            workspace_root: self.providers.root(),
            cfg_features: self.cfg_features.as_deref(),
            config_text: self.config_text.as_deref(),
            test_intent_text: self.test_intent_text.as_deref(),
            suppressions_text: self.suppressions_text.as_deref(),
        }
        .cache_key_and_portable_inputs_for_pass(files_content_hash, &self.providers)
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
    fingerprint_cached_key_and_portable_inputs(root, inputs, fingerprint).map(|(key, _)| key)
}

/// [`fingerprint_cached_workspace_key`] plus the in-tree values the key
/// computed (#10166), for the classified collect that keeps the portable
/// identity.
fn fingerprint_cached_key_and_portable_inputs(
    root: &Path,
    inputs: &WorkspaceKeyInputs,
    fingerprint: Option<&str>,
) -> Option<(RepoSeamCacheKey, PortableKeyInputs)> {
    let stored_hash = RepoCorpusFingerprintCache::at(root).lookup(root, fingerprint?)?;
    Some(inputs.cache_key_and_portable_inputs(stored_hash))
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
) -> Result<(), String> {
    let Some(fingerprint) = pre_read_fingerprint else {
        return cancellation::checkpoint();
    };
    let post_read = corpus_fingerprint(&state.workspace_root, &state.files);
    cancellation::checkpoint()?;
    if post_read.as_deref() != Some(fingerprint.as_str()) {
        // The corpus changed while it was being read; the signature no
        // longer describes the hashed bytes, so storing would be dishonest.
        return Ok(());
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
    cancellation::checkpoint()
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
    inputs: WorkspaceKeyInputs,
}

/// Test-only hook between the hashing read in
/// [`collect_workspace_state_from_files`] and the streaming index read, so
/// a test can change the workspace exactly where a concurrent edit would.
#[cfg(test)]
#[path = "seam_inventory/between_passes_tests.rs"]
mod between_passes;

/// Test-only raw-source lifetime instrument (#5132). Streamed file-fact
/// batches charge the bytes they hold until they drop, so the review path
/// can prove no raw source is live at evidence construction.
#[cfg(test)]
#[path = "seam_inventory/source_lifetime_probe_tests.rs"]
pub(in crate::analysis) mod source_lifetime_probe;

impl OwnedWorkspaceState {
    /// Build the file-fact index for this state's corpus. The build reads
    /// each file again, so it is refused when those bytes are not the ones
    /// this state hashed: the caller's cache key would otherwise name
    /// facts from a different workspace (#4996). Nothing is stored or
    /// returned as complete from a refused build.
    fn build_index(&self, config: &RiprConfig) -> Result<super::facts::CachedRustIndex, String> {
        let mut cached = self.build_index_keeping_all_tests(config)?;
        self.withhold_unreached_tests(config, &mut cached.index, None);
        Ok(cached)
    }

    /// [`Self::build_index`] without the #6979 drop, for a caller that reads
    /// only function facts and must not pay for the walk.
    fn build_index_keeping_all_tests(
        &self,
        config: &RiprConfig,
    ) -> Result<super::facts::CachedRustIndex, String> {
        // The fold is in input order, and `files_content_hash` folds sorted
        // paths, so the two compare only for sorted input.
        debug_assert!(self.files.windows(2).all(|pair| pair[0] <= pair[1]));
        let cached = rust_index::build_index_from_paths_with_cache_and_test_harnesses_and_consumed(
            &self.workspace_root,
            &self.files,
            harness_registrations(config),
            None,
            Arc::clone(&self.inputs.providers),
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
        let (cached, _) = self.build_index_single_pass_keeping(config, None)?;
        Ok(cached)
    }

    /// [`Self::build_index_single_pass`] that keeps the tests of `keep` and
    /// says whether a default `cargo test` leaves its tests out.
    fn build_index_single_pass_keeping(
        &mut self,
        config: &RiprConfig,
        keep: Option<&Path>,
    ) -> Result<(super::facts::CachedRustIndex, bool), String> {
        debug_assert!(self.files_content_hash.is_empty());
        debug_assert!(self.files.windows(2).all(|pair| pair[0] <= pair[1]));
        let mut cached =
            rust_index::build_index_from_paths_with_cache_and_test_harnesses_and_consumed(
                &self.workspace_root,
                &self.files,
                harness_registrations(config),
                Some(&mut self.consumed),
                Arc::clone(&self.inputs.providers),
            )?;
        self.files_content_hash = cached.files_content_hash.clone();
        let keep_unreached = self.withhold_unreached_tests(config, &mut cached.index, keep);
        Ok((cached, keep_unreached))
    }

    /// #6979: no seam evidence may credit a test that ripr can show a
    /// default `cargo test` does not run (the diff path's drop).
    fn withhold_unreached_tests(
        &self,
        config: &RiprConfig,
        index: &mut RustIndex,
        keep: Option<&Path>,
    ) -> bool {
        super::language::withhold_unreached_tests(
            &self.workspace_root,
            harness_registrations(config),
            index,
            keep,
        )
    }

    /// Re-read the corpus and require the bytes this state hashed (#9899).
    /// `build_index` makes this second-read check on the computing path; a
    /// persisted result is served without building an index, so it makes the
    /// same check here, over the same file set and hash, before it is
    /// accepted. A moved source is refused exactly as on the cold path.
    fn verify_corpus_unchanged(&self) -> Result<(), String> {
        if self.corpus_bytes_match_hash()? {
            Ok(())
        } else {
            Err(format!(
                "workspace Rust sources under {} changed during analysis; retry the run",
                self.workspace_root.display()
            ))
        }
    }

    /// Whether every corpus file still reads as the bytes `files_content_hash`
    /// names. A file that cannot be read is an error, as for the hashing read.
    fn corpus_bytes_match_hash(&self) -> Result<bool, String> {
        let mut builder = FilesContentHashBuilder::new();
        for path in &self.files {
            cancellation::checkpoint()?;
            let bytes = std::fs::read(self.workspace_root.join(path))
                .map_err(|err| format!("read {} failed: {err}", path.display()))?;
            builder.push(path, &bytes);
        }
        Ok(builder.finish() == self.files_content_hash)
    }

    /// Whether the corpus is still the one hashed into this state's key, so a
    /// result computed from it may be stored under that key. Where discovery
    /// took a stat signature (Unix, #3848) the signature must be unchanged:
    /// its ctime also catches an edit that was undone before the walk ended.
    /// Elsewhere the files are read again and must hash as before. A file
    /// that can no longer be read counts as changed.
    fn corpus_still_reads_as_hashed(
        &self,
        pre_read_fingerprint: Option<&str>,
    ) -> Result<bool, String> {
        match pre_read_fingerprint {
            Some(before) => {
                let after = corpus_fingerprint(&self.workspace_root, &self.files);
                cancellation::checkpoint()?;
                Ok(after.as_deref() == Some(before))
            }
            None => match self.corpus_bytes_match_hash() {
                Ok(matches) => Ok(matches),
                Err(_) => {
                    cancellation::checkpoint()?;
                    Ok(false)
                }
            },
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
        self.inputs.cache_key(self.files_content_hash.clone())
    }

    fn cache_key_and_portable_inputs(
        &self,
    ) -> (super::seam_cache::RepoSeamCacheKey, PortableKeyInputs) {
        self.inputs
            .cache_key_and_portable_inputs(self.files_content_hash.clone())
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
    inventory_seams_from_index_checked_with_seed_context(production_files, index, None)
}

/// [`inventory_seams_from_index_checked_with_context`] over `seed_context`,
/// a grip context an earlier walk of this same `index` already built: field
/// admission reads it instead of building its own, and it is returned for
/// the evidence pass whether or not admission needed it (#20591).
fn inventory_seams_from_index_checked_with_seed_context<'index>(
    production_files: &[PathBuf],
    index: &'index RustIndex,
    seed_context: Option<test_grip_evidence::CompactGripContext<'index>>,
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
    seams_from_index_files_with_seed_context(production_files, index, seed_context)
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
        // A few files cannot show that nothing in the workspace calls a
        // function; a caller that knows says so per lookup (#20755).
        index.uncalled_owner_vouch = Some(false);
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

    /// Classify the file's seams that `select` keeps, and return them with the
    /// number of seams in the file. `select` sees every seam of the file and
    /// answers one flag per seam, in order; a seam without a `true` flag gets
    /// no evidence pass. Evidence is per seam, so each returned entry equals
    /// its entry in the whole-file result. Every seam still goes through the
    /// same seam walk and admission, so the count is the whole-file result's
    /// length whenever every seam receives evidence. When the evidence
    /// context cannot be built (no seam receives evidence), the count still
    /// reports the seams found rather than zero.
    pub(crate) fn classify_in_file_where(
        &self,
        file: &Path,
        select: &SeamSelection<'_>,
    ) -> Result<(Vec<ClassifiedSeam>, usize), String> {
        let (seams, shared_context) = self.seams_in_file_with_context(file)?;
        let seams_in_file = seams.len();
        let keep = select(&seams);
        let seams = seams
            .into_iter()
            .zip(keep)
            .filter_map(|(seam, keep)| keep.then_some(seam))
            .collect::<Vec<_>>();
        let (evidence, evidence_limitations) =
            test_grip_evidence::evidence_for_seams_reporting_failure_with_shared_context(
                &seams,
                &self.index,
                shared_context,
            )?;
        require_complete_evidence(&evidence_limitations, "in-file seam classification")?;
        Ok((
            seam_classification::classify_seams(&seams, &evidence),
            seams_in_file,
        ))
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
    let mut cached = state.build_index_keeping_all_tests(config)?;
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
#[cfg(test)]
pub(crate) fn classify_seams_in_file_with_shared_index(
    root: &Path,
    config: &RiprConfig,
    file: &Path,
    evidence_files: &[PathBuf],
    seam_index: &mut Option<FileSeamIndex>,
) -> Result<Vec<ClassifiedSeam>, String> {
    classify_seams_in_file_with_shared_index_where(
        root,
        config,
        file,
        evidence_files,
        seam_index,
        false,
        &|seams| vec![true; seams.len()],
    )
    .map(|(classified, _)| classified)
}

/// Picks the seams of one file that get an evidence pass: one flag per seam
/// of the slice, in order (see [`FileSeamIndex::classify_in_file_where`]).
pub(crate) type SeamSelection<'a> = dyn Fn(&[RepoSeam]) -> Vec<bool> + 'a;

/// [`classify_seams_in_file_with_shared_index`] that classifies only the
/// seams `select` keeps (see [`FileSeamIndex::classify_in_file_where`])
/// and also returns the number of seams in the file.
/// `owner_unreferenced_in_workspace` is the caller's workspace-wide reading
/// for the finding it asks about: this index holds a few files and cannot
/// show that nothing calls a function (#20755).
pub(crate) fn classify_seams_in_file_with_shared_index_where(
    root: &Path,
    config: &RiprConfig,
    file: &Path,
    evidence_files: &[PathBuf],
    seam_index: &mut Option<FileSeamIndex>,
    owner_unreferenced_in_workspace: bool,
    select: &SeamSelection<'_>,
) -> Result<(Vec<ClassifiedSeam>, usize), String> {
    let context = production_role_context(root, config, std::iter::once(file));
    if !workspace::seeds_repo_seams(file, &context) {
        return Ok((Vec::new(), 0));
    }
    let mut files = vec![file.to_path_buf()];
    for evidence_file in evidence_files {
        if !files.contains(evidence_file) {
            files.push(evidence_file.clone());
        }
    }
    if let Some(index) = seam_index.as_mut().filter(|index| index.covers(&files)) {
        index.index.uncalled_owner_vouch = Some(owner_unreferenced_in_workspace);
        return index.classify_in_file_where(file, select);
    }
    let mut built = FileSeamIndex::build(root, config, &files)?;
    built.index.uncalled_owner_vouch = Some(owner_unreferenced_in_workspace);
    let classified = built.classify_in_file_where(file, select)?;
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
    seams_from_index_files_with_seed_context(production_files, index, None)
}

fn seams_from_index_files_with_seed_context<'index>(
    production_files: &[PathBuf],
    index: &'index RustIndex,
    seed_context: Option<test_grip_evidence::CompactGripContext<'index>>,
) -> Result<
    (
        Vec<RepoSeam>,
        Option<test_grip_evidence::CompactGripContext<'index>>,
    ),
    String,
> {
    let mut seams: Vec<RepoSeam> = Vec::new();
    let admission = FieldSeamAdmission::with_seed_context(index, seed_context);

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
            lookup: rust_index::FileOwnerLookup::new(facts.functions.iter()),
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
        let build = |shape: &ProbeShapeFact| {
            build_seam_from_shape(
                path,
                shape,
                &owners,
                &facts.source,
                &line_starts,
                &crlf_pairs,
                &arm_ranges,
            )
        };
        let shared = SharedOrigins::measure(&facts.probe_shapes, &twins, build);
        // One seam is live at a time: the bounded collector's live-object
        // bound holds per seam, not per file (#4997, #16996).
        for (shape, twin) in facts.probe_shapes.iter().zip(&twins) {
            if *twin {
                continue;
            }
            let Some(seam) = build(shape) else {
                continue;
            };
            let seam = shared.key(seam, &crlf_pairs);
            if admission.admits(&seam, &facts.source, &owners.lookup)? {
                seams.push(seam);
            }
        }
    }

    // Stable order: file, byte offset, kind, owner, origin extent — the
    // canonical seam ID fields, so the sort key and the dedup key agree.
    // Without `owner` in the sort, two seams with the same
    // (file, byte_offset, kind) but different owners would still be
    // adjacent after sorting (one byte belongs to one function), but
    // having the keys aligned makes the contract explicit. The extent
    // orders seams that share an origin, shortest first (#16996).
    seams.sort_by(|a, b| SeamSortKey::of(a).cmp(&SeamSortKey::of(b)));

    // Two probe shapes can land at the same byte offset with the same
    // kind and extent (e.g., a predicate counted by multiple traversal
    // passes). Dedup by canonical seam fields so the output is set-like.
    // Same-origin shapes of different extent (a one-line `a > 0 && b < 3`
    // and its first comparison `a > 0`) are distinct seams with distinct
    // IDs and both stay (#16996).
    seams.dedup_by(|a, b| SeamSortKey::of(a) == SeamSortKey::of(b));

    Ok((seams, admission.into_shared_context()))
}

/// Canonical sort identity shared by the legacy full sort and the bounded
/// collector (issue #4997): file, byte offset, kind as displayed, owner,
/// origin extent. Both paths sort and dedup by this one key, so a bounded
/// prefix equals the legacy sorted prefix.
#[derive(Clone, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
struct SeamSortKey {
    file: PathBuf,
    byte_offset: usize,
    kind: String,
    owner: String,
    origin_extent: usize,
}

impl SeamSortKey {
    fn of(seam: &RepoSeam) -> Self {
        Self {
            file: seam.file().to_path_buf(),
            byte_offset: seam.byte_offset(),
            kind: seam.kind().as_str().to_string(),
            owner: seam.owner().to_string(),
            origin_extent: seam.origin_extent(),
        }
    }
}

/// Which seams of one file share an origin with a shorter seam (#16996). A
/// one-line compound condition `a > 0 && b < 3` and its first comparison
/// `a > 0` start at the same byte with the same kind and owner, so the
/// origin-only ID cannot tell them apart and the inventory used to keep only
/// the shorter one. The diff producer names the whole condition, so its probe
/// ID re-minted no seam and the listed item could not be repaired. Among
/// seams sharing (origin, kind, owner) the shortest keeps the origin-only ID
/// it always had; each longer one is re-keyed with its extent. Seams of equal
/// extent at one origin are duplicates and get the same ID; the inventory's
/// dedup keeps one.
///
/// Only shapes whose start byte another shape of the file shares are built
/// here, one at a time, and dropped after their key and extent are noted, so
/// the caller can still stream one seam at a time. The decision reads only
/// this file's shapes, so it is the same on the full and the bounded path.
struct SharedOrigins {
    shortest: HashMap<(usize, &'static str, String), usize>,
}

impl SharedOrigins {
    fn measure(
        shapes: &[ProbeShapeFact],
        twins: &[bool],
        build: impl Fn(&ProbeShapeFact) -> Option<RepoSeam>,
    ) -> Self {
        let mut starts: HashMap<usize, usize> = HashMap::new();
        for (shape, twin) in shapes.iter().zip(twins) {
            if !twin {
                *starts.entry(shape.start_byte()).or_default() += 1;
            }
        }
        let mut shortest = HashMap::new();
        for (shape, twin) in shapes.iter().zip(twins) {
            if *twin
                || starts
                    .get(&shape.start_byte())
                    .is_none_or(|count| *count < 2)
            {
                continue;
            }
            let Some(seam) = build(shape) else {
                continue;
            };
            let extent = seam.origin_extent();
            shortest
                .entry(Self::origin(&seam))
                .and_modify(|current: &mut usize| *current = (*current).min(extent))
                .or_insert(extent);
        }
        Self { shortest }
    }

    fn origin(seam: &RepoSeam) -> (usize, &'static str, String) {
        (
            seam.byte_offset(),
            seam.kind().as_str(),
            seam.owner().to_string(),
        )
    }

    /// The seam with its canonical ID: re-keyed by extent when a shorter
    /// seam shares its origin, unchanged otherwise.
    fn key(&self, seam: RepoSeam, crlf_pairs: &CrlfPairPositions) -> RepoSeam {
        if self.shortest.is_empty() {
            return seam;
        }
        if self
            .shortest
            .get(&Self::origin(&seam))
            .is_some_and(|&min| seam.origin_extent() > min)
        {
            let identity_offset = crlf_pairs.normalized_identity_offset(seam.byte_offset());
            seam.with_shared_origin_extent(identity_offset)
        } else {
            seam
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
    limit: Option<usize>,
    peak_retained: usize,
}

impl BoundedSeamCollector {
    fn new(limit: Option<usize>) -> Self {
        Self {
            retained: BTreeMap::new(),
            seen: HashSet::new(),
            limit,
            peak_retained: 0,
        }
    }

    fn push(&mut self, seam: RepoSeam) {
        let key = SeamSortKey::of(&seam);
        if self.limit == COUNT_ONLY {
            // No second copy of the key is needed for the ordered prefix.
            self.seen.insert(key);
            return;
        }
        if !self.seen.insert(key.clone()) {
            return;
        }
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
            total_unique: self.seen.len(),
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
/// Production callers take the walk's grip context too
/// ([`inventory_seams_from_index_bounded_with_context`]).
#[cfg(test)]
pub(crate) fn inventory_seams_from_index_bounded(
    production_files: &[PathBuf],
    index: &RustIndex,
    limit: Option<usize>,
) -> Result<BoundedSeamInventory, String> {
    Ok(inventory_seams_from_index_bounded_with_context(
        PrimeEvidenceTables::No,
        production_files,
        index,
        limit,
    )?
    .0)
}

/// `inventory_seams_from_index_bounded` plus the field admission's grip
/// context when admission built one (Wave F2a; see
/// [`inventory_seams_from_index_checked_with_context`]).
pub(crate) fn inventory_seams_from_index_bounded_with_context<'index>(
    prime: PrimeEvidenceTables,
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
    let admission = FieldSeamAdmission::new(index);
    let token = cancellation::current_token();
    let overlay = crate::analysis::committed_source::current_overlay();
    // This walk is serial. Spare threads fill the two whole-index memos that
    // the evidence pass over the scoped seams, when it is too small to warm
    // its tables up front, would otherwise fill in line on the first worker
    // to ask while the others wait (#20591): the owner-side macro
    // binding sites, and, once field admission has built the grip context,
    // that context's trait-reach table. The scope joins both before the
    // context is handed on, so a cancelled or failed walk returns after a
    // started fill finishes, and the caller must not be a worker of the pool
    // the macro scan fans out over.
    std::thread::scope(|scope| -> Result<(), String> {
        // A thread the host refuses to start only forgoes the head start.
        let spare_thread = || std::thread::Builder::new().name("ripr-evidence-primer".to_string());
        if prime == PrimeEvidenceTables::Yes {
            // This memo needs only the index, so it starts with the walk.
            let token = token.clone();
            let overlay = overlay.clone();
            let _ = spare_thread().spawn_scoped(scope, move || {
                test_grip_evidence::prime_owner_macro_binding_sites(
                    index,
                    token.as_ref(),
                    &overlay,
                );
            });
        }
        let mut primer_started = false;
        for file in production_files {
            cancellation::checkpoint()?;
            // Checked before each file, so a context the last file's
            // admission built is left to the pass: nothing would overlap.
            if prime == PrimeEvidenceTables::Yes
                && !primer_started
                && let Some(context) = admission.context.get()
            {
                primer_started = true;
                let token = token.clone();
                let overlay = overlay.clone();
                let _ = spare_thread().spawn_scoped(scope, move || {
                    test_grip_evidence::prime_type_mentions(context, token.as_ref(), &overlay);
                });
            }
            let Some(facts) = index.files().get(file) else {
                continue;
            };
            if facts.probe_shapes.is_empty() {
                continue;
            }
            let owners = FileOwners {
                lookup: rust_index::FileOwnerLookup::new(facts.functions.iter()),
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
            // Arm spans are for returned seams. The sort key uses the arrow
            // offset and expression extent, and only field writes need evidence
            // for admission. Their spans come from the shape itself (#21684).
            let arm_ranges = if limit == COUNT_ONLY {
                BTreeMap::new()
            } else {
                match_arm_source_ranges(&facts.source, &facts.probe_shapes)
            };
            let twins = rust_index::error_path_twins(&facts.probe_shapes, &facts.source);
            let build = |shape: &ProbeShapeFact| {
                build_seam_from_shape(
                    file,
                    shape,
                    &owners,
                    &facts.source,
                    &line_starts,
                    &crlf_pairs,
                    &arm_ranges,
                )
            };
            let shared = SharedOrigins::measure(&facts.probe_shapes, &twins, build);
            // One seam is live at a time: the bounded collector's live-object
            // bound holds per seam, not per file (#4997, #16996).
            for (shape, twin) in facts.probe_shapes.iter().zip(&twins) {
                if *twin {
                    continue;
                }
                let Some(seam) = build(shape) else {
                    continue;
                };
                let seam = shared.key(seam, &crlf_pairs);
                if admission.admits(&seam, &facts.source, &owners.lookup)? {
                    collector.push(seam);
                }
            }
        }
        Ok(())
    })?;
    Ok((collector.finish(), admission.into_shared_context()))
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
    /// The grip context for the exact start check: the seed an earlier walk
    /// of this index handed over, else built on first need.
    context: std::cell::OnceCell<test_grip_evidence::CompactGripContext<'a>>,
    /// One parse of each file's struct declarations.
    tables: std::cell::RefCell<BTreeMap<PathBuf, Option<crate::analysis::classify::FieldTable>>>,
}

impl<'a> FieldSeamAdmission<'a> {
    fn new(index: &'a RustIndex) -> Self {
        Self::with_seed_context(index, None)
    }

    /// Admission over `seed_context` when an earlier walk of this same
    /// `index` already built a grip context, else one built on first need.
    fn with_seed_context(
        index: &'a RustIndex,
        seed_context: Option<test_grip_evidence::CompactGripContext<'a>>,
    ) -> Self {
        Self {
            index,
            read_names: std::cell::OnceCell::new(),
            context: seed_context
                .map(std::cell::OnceCell::from)
                .unwrap_or_default(),
            tables: std::cell::RefCell::new(BTreeMap::new()),
        }
    }

    /// The grip context admission holds (its seed, or the one it built on
    /// first need), if any, for reuse by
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
                                .find(|ch: char| {
                                    !(crate::analysis::is_name_letter(ch) || ch == '_')
                                })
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
        owners: &rust_index::FileOwnerLookup<'_>,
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
        let Some(owner) = owners.owner(seam.display_line()) else {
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

fn build_seam_from_shape(
    path: &Path,
    shape: &ProbeShapeFact,
    owners: &FileOwners<'_>,
    source: &str,
    line_starts: &[usize],
    crlf_pairs: &CrlfPairPositions,
    arm_ranges: &BTreeMap<usize, (usize, usize)>,
) -> Option<RepoSeam> {
    let kind = seam_kind_from_probe_shape(shape.kind)?;
    // RIPR-SPEC-0228 field writes (`self.count += 1`) get a seam only where
    // the diff-side rule (`assigned_field_path`) reads the write as the
    // owner's last word on one plain `self` field; that field is the
    // required check, graded only by the exact-read rule (#11398). Any other
    // field write stays a diff-scope probe: repo-scope grading has no read
    // rule for it, so it would grade a well-tested write as weakly gripped.
    let written_field = if kind == SeamKind::FieldConstruction
        && crate::analysis::classify::field_assignment_target(&shape.text).is_some()
    {
        Some(written_field_of_shape(
            owners.lookup.owner(shape.start_line())?,
            shape,
        )?)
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
    let owner_fact = owners.lookup.owner(shape.start_line())?;
    // Skip shapes whose owner is itself a test function (e.g.,
    // `#[test] fn ...` inside an in-file `#[cfg(test)] mod tests`).
    // the source-role model already excludes physical test files;
    // this catches inline test modules.
    if owner_fact.source_role.is_evidence_role() {
        return None;
    }
    // `FunctionFact.id` is built from `path.display()`, which uses native
    // separators (`\` on Windows, `/` elsewhere). Normalize so seam IDs
    // are stable across platforms.
    let owner = owner_fact.id.0.replace('\\', "/");
    let expression = shape.text.clone();
    let required_discriminator = match written_field {
        Some(field) => RequiredDiscriminator::FieldValue { field },
        None => required_discriminator_for(kind, &expression, owner_fact),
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
            return Some(seam);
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
        Some(span) => Some(seam.with_span(span)),
        None => Some(seam),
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
            .is_none_or(|before| !(crate::analysis::is_name_letter(before) || before == '_'));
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

fn required_discriminator_for(
    kind: SeamKind,
    expression: &str,
    owner: &rust_index::FunctionSummary,
) -> RequiredDiscriminator {
    match kind {
        SeamKind::PredicateBoundary => RequiredDiscriminator::BoundaryValue {
            description: expression.to_string(),
        },
        SeamKind::ErrorVariant => RequiredDiscriminator::ErrorVariant {
            // Store the producer-owned identity, not the surrounding return
            // expression. Activation evidence and route compatibility both
            // speak in terms of the exact error variant. Preserve an
            // unparseable expression so downstream checks remain fail-closed.
            // `owner_returned_error_variant` is the shared diff/repo identity
            // owner, so an `ok_or(Type::Variant)?` line (#6695) is
            // variant-gated here exactly as the diff-mode sink is: when `?`
            // converts the variant into another error type the owner
            // returns, the identity stays opaque (#6915).
            variant: crate::analysis::classify::owner_returned_error_variant(expression, owner)
                .unwrap_or_else(|| expression.to_string()),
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
mod tests;

#[cfg(all(test, feature = "lang-rust"))]
#[path = "file_guidance_inventory_tests.rs"]
mod file_guidance_inventory_tests;

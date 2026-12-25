//! Borrowed, byte-bounded classified-cache publication (#4999).
//!
//! Ordinary store memory is serializer scratch plus a bounded IO buffer.
//! Shard membership is chosen from encoded bytes first; record count is only a
//! secondary cap. Load/decode bounds remain the read-side sibling.

use super::related_test_table::PrettyTableSizer;
use super::{
    CACHE_ENVELOPE_DIGEST_DOMAIN, CLASSIFIED_SEAM_CACHE_STORE_IO_BUFFER_BYTES, CacheStoreStatus,
    CachedSeamLimitInfo, RepoSeamCacheKey, RepoSeamFactCache,
    SHARDED_CLASSIFIED_SEAM_CACHE_SCHEMA_VERSION, SHARDED_ENVELOPE_DIGEST_DOMAIN,
    ShardedCacheManifest, ShardedCacheShardRef, codec, encode_checksummed_pretty_to_writer,
    placeholder_payload_digest, resolve_sharded_cache_file,
};
use crate::analysis::seam_classification::ClassifiedSeam;
#[cfg(test)]
use crate::analysis::seam_classification::reset_classified_seam_clone_count;
use serde::Serialize;
use std::io::{self, Write};
use std::ops::Range;
use std::path::{Component, Path, PathBuf};

#[cfg(test)]
std::thread_local! {
    static STORE_IO_HIGH_WATER: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
    static PLAN_ENCODE_HIGH_WATER: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
    static FAIL_AFTER_SHARDS: std::cell::Cell<Option<usize>> = const { std::cell::Cell::new(None) };
    static FAIL_NEXT_FILL: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
    static FAIL_AFTER_PARK: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
    static AFTER_COMMIT_HOOK: std::cell::RefCell<Option<Box<dyn FnOnce()>>> =
        const { std::cell::RefCell::new(None) };
    static LOCK_WAIT_OVERRIDE: std::cell::Cell<Option<std::time::Duration>> =
        const { std::cell::Cell::new(None) };
    static PLAN_MODEL_MISMATCHES: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
    static MODEL_SKEW: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

/// Run `hook` once right after the next sharded manifest commit, standing in for a
/// competing process that restores an older single entry in that window.
#[cfg(test)]
pub(super) fn after_next_manifest_commit(hook: Box<dyn FnOnce()>) {
    AFTER_COMMIT_HOOK.with(|slot| *slot.borrow_mut() = Some(hook));
}

#[cfg(test)]
fn run_after_commit_hook() {
    if let Some(hook) = AFTER_COMMIT_HOOK.with(|slot| slot.borrow_mut().take()) {
        hook();
    }
}

#[cfg(test)]
pub(super) fn store_io_high_water() -> usize {
    STORE_IO_HIGH_WATER.with(std::cell::Cell::get)
}

#[cfg(test)]
pub(super) fn plan_encode_high_water() -> usize {
    PLAN_ENCODE_HIGH_WATER.with(std::cell::Cell::get)
}

#[cfg(test)]
pub(super) fn fail_after_writing_shards(count: usize) {
    FAIL_AFTER_SHARDS.with(|flag| flag.set(Some(count)));
}

#[cfg(test)]
fn fail_after_shards_value() -> Option<usize> {
    FAIL_AFTER_SHARDS.with(std::cell::Cell::get)
}

#[cfg(test)]
fn clear_fail_after_shards() {
    FAIL_AFTER_SHARDS.with(|flag| flag.set(None));
}

#[cfg(test)]
pub(super) fn fail_next_streamed_fill() {
    FAIL_NEXT_FILL.with(|flag| flag.set(true));
}

#[cfg(test)]
fn take_fail_next_fill() -> bool {
    FAIL_NEXT_FILL.with(std::cell::Cell::take)
}

#[cfg(test)]
pub(super) fn fail_after_parking_single_entry() {
    FAIL_AFTER_PARK.with(|flag| flag.set(true));
}

#[cfg(test)]
fn take_fail_after_park() -> bool {
    FAIL_AFTER_PARK.with(std::cell::Cell::take)
}

pub(super) fn publish_classified_generation(
    cache: &RepoSeamFactCache,
    key: &RepoSeamCacheKey,
    seams: &[ClassifiedSeam],
    limit_info: Option<&CachedSeamLimitInfo>,
    lexical_fallback_files: &[PathBuf],
    record_limit: usize,
    byte_ceiling: usize,
) -> Result<CacheStoreStatus, String> {
    key.require_reusable()?;
    #[cfg(test)]
    {
        reset_classified_seam_clone_count();
        STORE_IO_HIGH_WATER.with(|water| water.set(0));
        PLAN_ENCODE_HIGH_WATER.with(|water| water.set(0));
    }
    if record_limit == 0 {
        return Err("classified seam cache store limit must be positive".to_string());
    }
    if byte_ceiling == 0 {
        return Err("classified seam cache encoded shard ceiling must be positive".to_string());
    }
    // #17514: a link committed at the layer directory (or below it) would
    // carry the lock file, single entry or sharded generation outside the
    // cache base.
    for dir in [&cache.dir, &cache.sharded_dir] {
        if let Some(reason) = super::cache_store_dir_escape_reason(&cache.base, dir) {
            return Err(reason);
        }
    }
    crate::analysis::cancellation::checkpoint()?;
    let plan = plan_publication(
        key,
        seams,
        limit_info,
        lexical_fallback_files,
        record_limit,
        byte_ceiling,
    )?;
    if let PublicationPlan::SkipOversized {
        index,
        encoded_bytes,
    } = plan
    {
        return Ok(oversized_skip_status(index, encoded_bytes, byte_ceiling));
    }
    // A read-only caller (#13945) must not take the publication lock, create
    // generation directories, or sweep and park entries.
    if crate::atomic_file::cache_mutation_suppressed(&cache.dir) {
        return Ok(CacheStoreStatus {
            label: CACHE_READ_ONLY_LABEL.to_string(),
            advisory: None,
        });
    }
    // One writer per key from the first mutation through cleanup, so the
    // stat-then-remove and rollback-restore windows cannot interleave.
    let _publication_lock = match acquire_publication_lock(cache, key)? {
        PublicationLock::Held(lock) => Some(lock),
        PublicationLock::Unsupported => None,
        PublicationLock::Busy => {
            return Ok(CacheStoreStatus {
                label: PUBLICATION_BUSY_LABEL.to_string(),
                advisory: None,
            });
        }
    };
    match plan {
        PublicationPlan::SkipOversized {
            index,
            encoded_bytes,
        } => Ok(oversized_skip_status(index, encoded_bytes, byte_ceiling)),
        PublicationPlan::Single => {
            publish_single_entry(cache, key, seams, limit_info, lexical_fallback_files)
        }
        PublicationPlan::Sharded(ranges) => publish_sharded_generation(
            cache,
            key,
            seams,
            limit_info,
            lexical_fallback_files,
            record_limit,
            ranges,
        ),
    }
}

const CACHE_READ_ONLY_LABEL: &str = "skipped_cache_read_only";
const PUBLICATION_BUSY_LABEL: &str = "skipped_publication_busy";
const PUBLICATION_LOCK_WAIT: std::time::Duration = std::time::Duration::from_secs(2);
const PUBLICATION_LOCK_POLL: std::time::Duration = std::time::Duration::from_millis(20);

fn publication_lock_wait() -> std::time::Duration {
    #[cfg(test)]
    if let Some(wait) = LOCK_WAIT_OVERRIDE.with(std::cell::Cell::get) {
        return wait;
    }
    PUBLICATION_LOCK_WAIT
}

/// Holds the advisory lock until dropped. The OS also releases it when the
/// file closes or the process dies, so a crashed writer never leaves a stale lock.
struct PublicationLockGuard(std::fs::File);

impl Drop for PublicationLockGuard {
    fn drop(&mut self) {
        let _ = self.0.unlock();
    }
}

enum PublicationLock {
    Held(PublicationLockGuard),
    /// Another writer holds the key past the wait; skip rather than race it.
    Busy,
    /// The lock file or the filesystem cannot lock; publish as before.
    Unsupported,
}

/// Take the per-key advisory publication lock in the sharded layer directory.
/// Readers never lock. A cache that cannot lock (read-only mount, a
/// filesystem without advisory locks) keeps the unlocked behavior, since
/// cache writes are best effort. Cancellation is checked while waiting.
fn acquire_publication_lock(
    cache: &RepoSeamFactCache,
    key: &RepoSeamCacheKey,
) -> Result<PublicationLock, String> {
    let stem = key.filename();
    let stem = stem.strip_suffix(".json").unwrap_or(stem.as_str());
    let name = format!("{stem}.lock");
    if std::fs::create_dir_all(&cache.sharded_dir).is_err() {
        return Ok(PublicationLock::Unsupported);
    }
    // #17514: opening the lock would create the file a link points at.
    let path = cache.sharded_dir.join(name);
    if let Some(reason) = super::cache_store_dir_escape_reason(&cache.base, &path) {
        return Err(reason);
    }
    let Ok(file) = std::fs::OpenOptions::new()
        .create(true)
        .truncate(false)
        .write(true)
        .open(path)
    else {
        return Ok(PublicationLock::Unsupported);
    };
    let deadline = std::time::Instant::now() + publication_lock_wait();
    loop {
        match file.try_lock() {
            Ok(()) => return Ok(PublicationLock::Held(PublicationLockGuard(file))),
            Err(std::fs::TryLockError::WouldBlock) => {
                if std::time::Instant::now() >= deadline {
                    return Ok(PublicationLock::Busy);
                }
                crate::analysis::cancellation::checkpoint()?;
                std::thread::sleep(PUBLICATION_LOCK_POLL);
            }
            Err(std::fs::TryLockError::Error(_)) => return Ok(PublicationLock::Unsupported),
        }
    }
}

enum PublicationPlan {
    Single,
    Sharded(Vec<Range<usize>>),
    SkipOversized {
        /// Record that cannot fit; `None` when the metadata around the records overflows.
        index: Option<usize>,
        encoded_bytes: usize,
    },
}

fn plan_publication(
    key: &RepoSeamCacheKey,
    seams: &[ClassifiedSeam],
    limit_info: Option<&CachedSeamLimitInfo>,
    lexical_fallback_files: &[PathBuf],
    record_limit: usize,
    byte_ceiling: usize,
) -> Result<PublicationPlan, String> {
    let mut concurrent_plan = None;
    if seams.len() <= record_limit {
        let single = borrowed_cache_envelope(key, seams, limit_info, lexical_fallback_files);
        if seams.is_empty() || !plan_overlap_enabled() {
            if checksummed_pretty_fits(&single, byte_ceiling)? {
                return Ok(PublicationPlan::Single);
            }
            if seams.is_empty() {
                return Ok(PublicationPlan::SkipOversized {
                    index: None,
                    encoded_bytes: checksummed_pretty_len(&single)?,
                });
            }
        } else {
            match probe_single_while_planning(&single, key, seams, record_limit, byte_ceiling)? {
                SingleProbe::Fits => return Ok(PublicationPlan::Single),
                SingleProbe::Sharded(plan) => concurrent_plan = Some(plan),
            }
        }
    }
    let plan = match concurrent_plan {
        Some(plan) => plan,
        None => plan_shard_ranges(key, seams, record_limit, byte_ceiling)?,
    };
    let ranges = match plan {
        ShardPlan::Ranges(ranges) => ranges,
        ShardPlan::Oversized { index } => {
            let encoded_bytes = single_record_shard_len(key, seams, index)?;
            return Ok(PublicationPlan::SkipOversized {
                index: Some(index),
                encoded_bytes,
            });
        }
        ShardPlan::Superseded => {
            return Err("classified cache shard plan was superseded without a result".to_string());
        }
    };
    Ok(PublicationPlan::Sharded(ranges))
}

enum SingleProbe {
    Fits,
    Sharded(ShardPlan),
}

/// Whether one entry holds every seam, answered while the shard plan runs on
/// this thread: both cost one serialization pass, so a store too large for one
/// entry (the common cold case) no longer pays for them in sequence. The
/// answer that finishes first ends the other early, so a store that fits one
/// entry pays no more than the probe alone, and a failed plan stops the probe.
fn probe_single_while_planning(
    single: &(impl Serialize + Sync),
    key: &RepoSeamCacheKey,
    seams: &[ClassifiedSeam],
    record_limit: usize,
    byte_ceiling: usize,
) -> Result<SingleProbe, String> {
    use std::sync::atomic::{AtomicBool, Ordering};

    let token = crate::analysis::cancellation::current_token();
    let plan_abort = AtomicBool::new(false);
    let probe_abort = AtomicBool::new(false);
    std::thread::scope(|scope| {
        let probe = if shard_spawn_blocked() {
            Err(io::Error::other("injected plan probe spawn failure"))
        } else {
            std::thread::Builder::new()
                .name("ripr-cache-plan-probe".to_string())
                .stack_size(SHARD_PUBLISH_WORKER_STACK_BYTES)
                .spawn_scoped(scope, || {
                    crate::analysis::cancellation::with_optional_token(token.as_ref(), || {
                        let outcome = checksummed_pretty_len_within_abortable(
                            single,
                            byte_ceiling,
                            &probe_abort,
                        );
                        if matches!(outcome, Ok(Some(_))) {
                            plan_abort.store(true, Ordering::Release);
                        }
                        outcome
                    })
                })
        };
        let Ok(probe) = probe else {
            // No thread for the probe: answer in sequence.
            if checksummed_pretty_fits(single, byte_ceiling)? {
                return Ok(SingleProbe::Fits);
            }
            return Ok(SingleProbe::Sharded(plan_shard_ranges(
                key,
                seams,
                record_limit,
                byte_ceiling,
            )?));
        };
        let planned =
            plan_shard_ranges_overlapped(key, seams, record_limit, byte_ceiling, Some(&plan_abort));
        if planned.is_err() {
            probe_abort.store(true, Ordering::Release);
        }
        let probed = probe
            .join()
            .map_err(|panic| format!("classified cache plan probe panicked: {panic:?}"))?;
        match probed {
            Ok(Some(_)) => Ok(SingleProbe::Fits),
            Ok(None) => Ok(SingleProbe::Sharded(planned?)),
            Err(error) => {
                // An aborted probe only follows a plan failure, which wins.
                planned?;
                Err(error)
            }
        }
    })
}

fn single_record_shard_len(
    key: &RepoSeamCacheKey,
    seams: &[ClassifiedSeam],
    index: usize,
) -> Result<usize, String> {
    let Some(slice) = seams.get(index..index.saturating_add(1)) else {
        return Err("oversized classified cache record index is out of bounds".to_string());
    };
    checksummed_pretty_len(&borrowed_shard_envelope(key, index, seams.len(), slice))
}

fn oversized_skip_status(
    index: Option<usize>,
    encoded_bytes: usize,
    byte_ceiling: usize,
) -> CacheStoreStatus {
    let (label, subject) = match index {
        Some(index) => (
            format!("skipped_oversized_record_index_{index}_ceiling_{byte_ceiling}"),
            format!("seam record {index}"),
        ),
        None => (
            format!("skipped_oversized_metadata_ceiling_{byte_ceiling}"),
            "the cache metadata".to_string(),
        ),
    };
    CacheStoreStatus {
        label,
        advisory: Some(format!(
            "classified seam cache not stored: {subject} encodes to {encoded_bytes} bytes, above the {byte_ceiling}-byte ceiling, so every run recomputes; set RIPR_CLASSIFIED_SEAM_CACHE_SHARD_BYTES to at least {encoded_bytes} to restore warm runs"
        )),
    }
}

enum ShardPlan {
    Ranges(Vec<Range<usize>>),
    Oversized {
        index: usize,
    },
    /// The concurrent single-entry probe found that everything fits one entry.
    Superseded,
}

fn plan_shard_ranges(
    key: &RepoSeamCacheKey,
    seams: &[ClassifiedSeam],
    record_limit: usize,
    byte_ceiling: usize,
) -> Result<ShardPlan, String> {
    if plan_overlap_enabled() {
        return plan_shard_ranges_overlapped(key, seams, record_limit, byte_ceiling, None);
    }
    if seams.is_empty() {
        return Ok(ShardPlan::Ranges(Vec::new()));
    }
    let conservative_shard_count = seams.len();
    let mut ranges = Vec::new();
    let mut start = 0;
    while start < seams.len() {
        let max_end = start.saturating_add(record_limit).min(seams.len());
        let planned = match modeled_fitting_end(
            key,
            seams,
            start,
            max_end,
            ranges.len(),
            conservative_shard_count,
            byte_ceiling,
        )? {
            Some(end) => Some(end),
            None => largest_fitting_end(
                key,
                seams,
                start,
                max_end,
                ranges.len(),
                conservative_shard_count,
                byte_ceiling,
            )?,
        };
        match planned {
            Some(end) => ranges.push(start..end),
            None => return Ok(ShardPlan::Oversized { index: start }),
        }
        start = ranges
            .last()
            .map(|range| range.end)
            .ok_or_else(|| "classified cache shard planner lost the current range".to_string())?;
    }
    Ok(ShardPlan::Ranges(ranges))
}

/// A shard end from the size model whose real encode is still being checked.
#[derive(Clone, Copy)]
struct ModeledShard {
    start: usize,
    end: usize,
    length: usize,
}

enum Verification<'scope> {
    Running(std::thread::ScopedJoinHandle<'scope, Result<bool, String>>),
    Done(Result<bool, String>),
}

struct PendingShard<'scope> {
    index: usize,
    start: usize,
    verification: Verification<'scope>,
}

impl PendingShard<'_> {
    fn matches_real_encode(self) -> Result<bool, String> {
        match self.verification {
            Verification::Done(outcome) => outcome,
            Verification::Running(handle) => handle.join().map_err(|panic| {
                format!("classified cache shard verification panicked: {panic:?}")
            })?,
        }
    }
}

/// [`plan_shard_ranges`] with each shard's real-encode check running while the
/// next shard is modeled. The next shard starts where the unchecked one ends;
/// if the check disagrees with the model, that speculation is dropped and the
/// shard is replanned by the probing search, so the ranges are the ones the
/// sequential planner chooses. `abort` ends planning with
/// [`ShardPlan::Superseded`] once the whole store is known to fit one entry.
fn plan_shard_ranges_overlapped(
    key: &RepoSeamCacheKey,
    seams: &[ClassifiedSeam],
    record_limit: usize,
    byte_ceiling: usize,
    abort: Option<&std::sync::atomic::AtomicBool>,
) -> Result<ShardPlan, String> {
    if seams.is_empty() {
        return Ok(ShardPlan::Ranges(Vec::new()));
    }
    let conservative_shard_count = seams.len();
    std::thread::scope(|scope| {
        let mut ranges: Vec<Range<usize>> = Vec::new();
        let mut pending: Option<PendingShard<'_>> = None;
        let mut start: usize = 0;
        loop {
            if abort.is_some_and(|flag| flag.load(std::sync::atomic::Ordering::Acquire)) {
                if let Some(pending) = pending.take() {
                    let _ = pending.matches_real_encode();
                }
                return Ok(ShardPlan::Superseded);
            }
            let index = ranges.len();
            let max_end = start.saturating_add(record_limit).min(seams.len());
            // Modeled while the previous shard's real encode runs.
            let modeled = if start < seams.len() {
                model_shard_end(
                    key,
                    seams,
                    start,
                    max_end,
                    index,
                    conservative_shard_count,
                    byte_ceiling,
                )?
            } else {
                None
            };
            if let Some(previous) = pending.take() {
                let (previous_index, previous_start) = (previous.index, previous.start);
                if !previous.matches_real_encode()? {
                    #[cfg(test)]
                    PLAN_MODEL_MISMATCHES.with(|count| count.set(count.get().saturating_add(1)));
                    // Whatever was modeled after it started from the wrong end.
                    ranges.truncate(previous_index);
                    let previous_max = previous_start.saturating_add(record_limit).min(seams.len());
                    let Some(end) = largest_fitting_end(
                        key,
                        seams,
                        previous_start,
                        previous_max,
                        previous_index,
                        conservative_shard_count,
                        byte_ceiling,
                    )?
                    else {
                        return Ok(ShardPlan::Oversized {
                            index: previous_start,
                        });
                    };
                    ranges.push(previous_start..end);
                    start = end;
                    continue;
                }
            }
            if start >= seams.len() {
                return Ok(ShardPlan::Ranges(ranges));
            }
            let Some(modeled) = modeled else {
                let Some(end) = largest_fitting_end(
                    key,
                    seams,
                    start,
                    max_end,
                    index,
                    conservative_shard_count,
                    byte_ceiling,
                )?
                else {
                    return Ok(ShardPlan::Oversized { index: start });
                };
                ranges.push(start..end);
                start = end;
                continue;
            };
            let verification = spawn_shard_verification(
                scope,
                key,
                seams,
                index,
                conservative_shard_count,
                byte_ceiling,
                modeled,
            );
            ranges.push(start..modeled.end);
            pending = Some(PendingShard {
                index,
                start,
                verification,
            });
            start = modeled.end;
        }
    })
}

fn spawn_shard_verification<'scope, 'env>(
    scope: &'scope std::thread::Scope<'scope, 'env>,
    key: &'env RepoSeamCacheKey,
    seams: &'env [ClassifiedSeam],
    shard_index: usize,
    conservative_shard_count: usize,
    byte_ceiling: usize,
    modeled: ModeledShard,
) -> Verification<'scope> {
    // Copy: it runs on a new thread, or here when none can be started.
    let verify = move || {
        verify_modeled_shard(
            key,
            seams,
            shard_index,
            conservative_shard_count,
            byte_ceiling,
            &modeled,
        )
    };
    if shard_spawn_blocked() {
        return Verification::Done(verify());
    }
    let token = crate::analysis::cancellation::current_token();
    match std::thread::Builder::new()
        .name("ripr-cache-plan-verify".to_string())
        .stack_size(SHARD_PUBLISH_WORKER_STACK_BYTES)
        .spawn_scoped(scope, move || {
            crate::analysis::cancellation::with_optional_token(token.as_ref(), verify)
        }) {
        Ok(handle) => Verification::Running(handle),
        // No thread for it: check here, in sequence.
        Err(_) => Verification::Done(verify()),
    }
}

/// The shard's end from [`PrettyTableSizer`]: one encode per seam instead of
/// one per probe of a growing prefix (#5364). The modeled length of the
/// chosen shard is checked against one real encode, bounded by the ceiling,
/// so a shard can never exceed it. `None` sends the caller to the probing
/// search: when the first seam alone does not fit, or when the model and the
/// encode disagree.
fn modeled_fitting_end(
    key: &RepoSeamCacheKey,
    seams: &[ClassifiedSeam],
    start: usize,
    max_end: usize,
    shard_index: usize,
    conservative_shard_count: usize,
    byte_ceiling: usize,
) -> Result<Option<usize>, String> {
    let Some(modeled) = model_shard_end(
        key,
        seams,
        start,
        max_end,
        shard_index,
        conservative_shard_count,
        byte_ceiling,
    )?
    else {
        return Ok(None);
    };
    if verify_modeled_shard(
        key,
        seams,
        shard_index,
        conservative_shard_count,
        byte_ceiling,
        &modeled,
    )? {
        return Ok(Some(modeled.end));
    }
    #[cfg(test)]
    PLAN_MODEL_MISMATCHES.with(|count| count.set(count.get().saturating_add(1)));
    Ok(None)
}

/// The end and modeled length of the shard starting at `start`, from the
/// sizer alone. `None` when the first seam does not fit.
fn model_shard_end(
    key: &RepoSeamCacheKey,
    seams: &[ClassifiedSeam],
    start: usize,
    max_end: usize,
    shard_index: usize,
    conservative_shard_count: usize,
    byte_ceiling: usize,
) -> Result<Option<ModeledShard>, String> {
    let empty = borrowed_shard_envelope(key, shard_index, conservative_shard_count, &[]);
    let Some(base) = checksummed_pretty_len_within(&empty, byte_ceiling)? else {
        return Ok(None);
    };
    let mut sizer = PrettyTableSizer::default();
    let mut end = start;
    while end < max_end {
        crate::analysis::cancellation::checkpoint()?;
        let Some(seam) = seams.get(end) else {
            break;
        };
        let measured = sizer.measure(seam)?;
        if base.saturating_add(sizer.bytes_over_empty_with(&measured)) > byte_ceiling {
            break;
        }
        sizer.add(measured)?;
        end = end.saturating_add(1);
    }
    if end == start {
        return Ok(None);
    }
    let length = base.saturating_add(sizer.bytes_over_empty());
    #[cfg(test)]
    let length = length.saturating_add(MODEL_SKEW.with(std::cell::Cell::get));
    Ok(Some(ModeledShard { start, end, length }))
}

/// Whether one real encode of the modeled shard, bounded by the ceiling, has
/// the modeled length.
fn verify_modeled_shard(
    key: &RepoSeamCacheKey,
    seams: &[ClassifiedSeam],
    shard_index: usize,
    conservative_shard_count: usize,
    byte_ceiling: usize,
    modeled: &ModeledShard,
) -> Result<bool, String> {
    let Some(slice) = seams.get(modeled.start..modeled.end) else {
        return Ok(false);
    };
    let envelope = borrowed_shard_envelope(key, shard_index, conservative_shard_count, slice);
    Ok(checksummed_pretty_len_within(&envelope, byte_ceiling)? == Some(modeled.length))
}

fn largest_fitting_end(
    key: &RepoSeamCacheKey,
    seams: &[ClassifiedSeam],
    start: usize,
    max_end: usize,
    shard_index: usize,
    conservative_shard_count: usize,
    byte_ceiling: usize,
) -> Result<Option<usize>, String> {
    if start >= max_end {
        return Ok(None);
    }
    if !prefix_fits(
        key,
        seams,
        start,
        start.saturating_add(1),
        shard_index,
        conservative_shard_count,
        byte_ceiling,
    )? {
        return Ok(None);
    }
    let mut best = start.saturating_add(1);
    let mut step = 1usize;
    while best < max_end {
        let probe = best.saturating_add(step).min(max_end);
        if prefix_fits(
            key,
            seams,
            start,
            probe,
            shard_index,
            conservative_shard_count,
            byte_ceiling,
        )? {
            best = probe;
            if best == max_end {
                return Ok(Some(best));
            }
            step = step.saturating_mul(2).max(1);
            continue;
        }
        let mut low = best.saturating_add(1);
        let mut high = probe.saturating_sub(1);
        while low <= high {
            let mid = low.saturating_add(high.saturating_sub(low) / 2);
            if prefix_fits(
                key,
                seams,
                start,
                mid,
                shard_index,
                conservative_shard_count,
                byte_ceiling,
            )? {
                best = mid;
                low = mid.saturating_add(1);
            } else {
                high = mid.saturating_sub(1);
            }
        }
        return Ok(Some(best));
    }
    Ok(Some(best))
}

fn prefix_fits(
    key: &RepoSeamCacheKey,
    seams: &[ClassifiedSeam],
    start: usize,
    end: usize,
    shard_index: usize,
    conservative_shard_count: usize,
    byte_ceiling: usize,
) -> Result<bool, String> {
    let Some(slice) = seams.get(start..end) else {
        return Ok(false);
    };
    let envelope = borrowed_shard_envelope(key, shard_index, conservative_shard_count, slice);
    checksummed_pretty_fits(&envelope, byte_ceiling)
}

fn publish_single_entry(
    cache: &RepoSeamFactCache,
    key: &RepoSeamCacheKey,
    seams: &[ClassifiedSeam],
    limit_info: Option<&CachedSeamLimitInfo>,
    lexical_fallback_files: &[PathBuf],
) -> Result<CacheStoreStatus, String> {
    std::fs::create_dir_all(&cache.dir).map_err(|err| format!("create cache dir failed: {err}"))?;
    let envelope = borrowed_cache_envelope(key, seams, limit_info, lexical_fallback_files);
    let digest = super::semantic_body_digest(CACHE_ENVELOPE_DIGEST_DOMAIN, &envelope)?;
    stream_checksummed_cache_file(cache.entry_path(key), "cache", &envelope, digest)?;
    Ok(CacheStoreStatus {
        label: "ok".to_string(),
        advisory: None,
    })
}

fn publish_sharded_generation(
    cache: &RepoSeamFactCache,
    key: &RepoSeamCacheKey,
    seams: &[ClassifiedSeam],
    limit_info: Option<&CachedSeamLimitInfo>,
    lexical_fallback_files: &[PathBuf],
    record_limit: usize,
    ranges: Vec<Range<usize>>,
) -> Result<CacheStoreStatus, String> {
    if ranges.is_empty() {
        return Err("sharded classified cache publication requires at least one shard".to_string());
    }
    let shard_count = ranges.len();
    let started_at = std::time::SystemTime::now();
    let sharded_dir = cache.sharded_entry_dir(key);
    if let Some(reason) = super::cache_store_dir_escape_reason(&cache.base, &sharded_dir) {
        return Err(reason);
    }
    std::fs::create_dir_all(&sharded_dir)
        .map_err(|err| format!("create sharded cache dir failed: {err}"))?;
    let previous = read_previous_manifest(cache, key);
    let publication_id = publication_id();
    let generation_dir = sharded_dir.join(format!("g{publication_id}"));
    std::fs::create_dir_all(&generation_dir)
        .map_err(|err| format!("create sharded cache generation dir failed: {err}"))?;
    let mut unpublished = UnpublishedGeneration::new(generation_dir);
    let workers = shard_publish_workers(shard_count);
    let shard_refs = if workers > 1 {
        write_shards_in_parallel(key, seams, &ranges, &sharded_dir, &publication_id, workers)?
    } else {
        let mut shard_refs = Vec::with_capacity(shard_count);
        for (index, range) in ranges.iter().enumerate() {
            crate::analysis::cancellation::checkpoint()?;
            #[cfg(test)]
            if fail_after_shards_value() == Some(index) {
                clear_fail_after_shards();
                return Err(
                    "injected sharded cache publication failure before remaining shards"
                        .to_string(),
                );
            }
            shard_refs.push(write_shard(
                key,
                seams,
                range,
                index,
                shard_count,
                &sharded_dir,
                &publication_id,
            )?);
        }
        shard_refs
    };
    crate::analysis::cancellation::checkpoint()?;
    #[cfg(test)]
    if fail_after_shards_value() == Some(shard_count) {
        clear_fail_after_shards();
        return Err("injected sharded cache publication failure before manifest".to_string());
    }
    let mut parked = ParkedSingleEntry::park(
        cache.entry_path(key),
        cache.sharded_manifest_path(key),
        &publication_id,
    )?;
    #[cfg(test)]
    if take_fail_after_park() {
        return Err(
            "injected sharded cache publication failure after parking the single entry".to_string(),
        );
    }
    crate::analysis::cancellation::checkpoint()?;
    let manifest = ShardedCacheManifest::new(
        key.clone(),
        seams.len(),
        shard_count,
        shard_refs,
        limit_info.cloned(),
        lexical_fallback_files.to_vec(),
    );
    let digest = manifest.expected_digest()?;
    let manifest_path = cache.sharded_manifest_path(key);
    stream_checksummed_cache_file(manifest_path, "sharded cache manifest", &manifest, digest)?;
    if let Some(parked) = parked.as_mut() {
        parked.commit();
    }
    unpublished.retain();
    #[cfg(test)]
    run_after_commit_hook();
    remove_single_entry_older_than(&cache.entry_path(key), started_at);
    if let Some(previous) = previous {
        remove_replaced_generation_files(&sharded_dir, &previous, &publication_id);
    }
    sweep_orphan_generations(
        &sharded_dir,
        std::time::SystemTime::now(),
        ORPHAN_GENERATION_GRACE,
    );
    Ok(CacheStoreStatus {
        label: format!(
            "sharded_ok_seams_{}_shards_{}_limit_{}",
            seams.len(),
            shard_count,
            record_limit
        ),
        advisory: None,
    })
}

/// Encode and atomically write one shard of a generation.
fn write_shard(
    key: &RepoSeamCacheKey,
    seams: &[ClassifiedSeam],
    range: &Range<usize>,
    index: usize,
    shard_count: usize,
    sharded_dir: &Path,
    publication_id: &str,
) -> Result<ShardedCacheShardRef, String> {
    let Some(chunk) = seams.get(range.start..range.end) else {
        return Err("classified cache shard range is out of bounds".to_string());
    };
    let file = format!("g{publication_id}/shard-{index:05}.json");
    let path = resolve_sharded_cache_file(sharded_dir, &file)?;
    let envelope = borrowed_shard_envelope(key, index, shard_count, chunk);
    let digest = super::semantic_body_digest(SHARDED_ENVELOPE_DIGEST_DOMAIN, &envelope)?;
    stream_checksummed_cache_file(path, "sharded cache file", &envelope, digest)?;
    Ok(ShardedCacheShardRef {
        index,
        file,
        seams: chunk.len(),
    })
}

/// Shard encoding is CPU-bound (a digest pass and a write pass per shard) and
/// shards are independent files, so a few workers cut the wall clock of a large
/// publication. The cap keeps serializer scratch bounded: each worker holds one
/// shard's encode state plus the fixed IO buffer.
const SHARD_PUBLISH_MAX_WORKERS: usize = 4;
const SHARD_PUBLISH_WORKER_STACK_BYTES: usize = 16 * 1024 * 1024;

#[cfg(test)]
std::thread_local! {
    static SHARD_WORKERS_OVERRIDE: std::cell::Cell<Option<usize>> =
        const { std::cell::Cell::new(None) };
}

/// Tests observe thread-local counters, so they publish serially unless a test
/// asks for workers.
#[cfg(test)]
pub(super) fn with_shard_publish_workers<T>(workers: usize, run: impl FnOnce() -> T) -> T {
    let previous = SHARD_WORKERS_OVERRIDE.with(|slot| slot.replace(Some(workers)));
    let result = run();
    SHARD_WORKERS_OVERRIDE.with(|slot| slot.set(previous));
    result
}

#[cfg(test)]
std::thread_local! {
    static SHARD_SPAWN_BLOCKED: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

/// Run `run` with every shard-writer spawn refused, as a thread limit would.
#[cfg(test)]
pub(super) fn with_blocked_shard_spawns<T>(run: impl FnOnce() -> T) -> T {
    let previous = SHARD_SPAWN_BLOCKED.with(|flag| flag.replace(true));
    let result = run();
    SHARD_SPAWN_BLOCKED.with(|flag| flag.set(previous));
    result
}

#[cfg(test)]
fn shard_spawn_blocked() -> bool {
    SHARD_SPAWN_BLOCKED.with(std::cell::Cell::get)
}

#[cfg(not(test))]
fn shard_spawn_blocked() -> bool {
    false
}

#[cfg(test)]
fn shard_publish_workers(shard_count: usize) -> usize {
    SHARD_WORKERS_OVERRIDE
        .with(std::cell::Cell::get)
        .unwrap_or(1)
        .clamp(1, SHARD_PUBLISH_MAX_WORKERS)
        .min(shard_count)
}

#[cfg(not(test))]
fn shard_publish_workers(shard_count: usize) -> usize {
    std::thread::available_parallelism()
        .map_or(1, std::num::NonZeroUsize::get)
        .clamp(1, SHARD_PUBLISH_MAX_WORKERS)
        .min(shard_count)
}

/// Planning overlaps its encode checks and the single-entry probe only where
/// a second thread can run; tests plan serially unless they ask for workers.
fn plan_overlap_enabled() -> bool {
    shard_publish_workers(2) > 1
}

/// Write every shard with `workers` threads. Shards are claimed in index order;
/// the first failure stops further claims and the lowest-index error is
/// returned, so the outcome does not depend on scheduling. Workers carry the
/// caller's cancellation context and check it before each shard.
fn write_shards_in_parallel(
    key: &RepoSeamCacheKey,
    seams: &[ClassifiedSeam],
    ranges: &[Range<usize>],
    sharded_dir: &Path,
    publication_id: &str,
    workers: usize,
) -> Result<Vec<ShardedCacheShardRef>, String> {
    use std::sync::Mutex;
    use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};

    let shard_count = ranges.len();
    let token = crate::analysis::cancellation::current_token();
    let next = AtomicUsize::new(0);
    let stop = AtomicBool::new(false);
    let results: Mutex<Vec<Option<Result<ShardedCacheShardRef, String>>>> =
        Mutex::new((0..shard_count).map(|_| None).collect());
    std::thread::scope(|scope| {
        let mut started = Vec::with_capacity(workers);
        for _ in 0..workers {
            let spawned = if shard_spawn_blocked() {
                Err(io::Error::other("injected shard writer spawn failure"))
            } else {
                std::thread::Builder::new()
                    .name("ripr-cache-shard".to_string())
                    .stack_size(SHARD_PUBLISH_WORKER_STACK_BYTES)
                    .spawn_scoped(scope, || {
                        crate::analysis::cancellation::with_optional_token(token.as_ref(), || {
                            while !stop.load(Ordering::Acquire) {
                                let index = next.fetch_add(1, Ordering::AcqRel);
                                let Some(range) = ranges.get(index) else {
                                    break;
                                };
                                let outcome =
                                    crate::analysis::cancellation::checkpoint().and_then(|()| {
                                        write_shard(
                                            key,
                                            seams,
                                            range,
                                            index,
                                            shard_count,
                                            sharded_dir,
                                            publication_id,
                                        )
                                    });
                                if outcome.is_err() {
                                    stop.store(true, Ordering::Release);
                                }
                                if let Ok(mut slots) = results.lock()
                                    && let Some(slot) = slots.get_mut(index)
                                {
                                    *slot = Some(outcome);
                                }
                            }
                        });
                    })
            };
            let Ok(worker) = spawned else {
                // Workers already started keep claiming; whatever they do not
                // reach is written on the caller thread below.
                break;
            };
            started.push(worker);
        }
        // The scope waits for the workers anyway. Joining also keeps their
        // handles from being dropped, which would detach threads that may be
        // exiting: glibc can crash there (#17818). A worker panic still
        // reaches the caller, as it does from an unjoined scoped thread.
        let mut panicked = None;
        for worker in started {
            if let Err(payload) = worker.join() {
                panicked = Some(payload);
            }
        }
        if let Some(payload) = panicked {
            std::panic::resume_unwind(payload);
        }
    });
    let slots = results
        .into_inner()
        .map_err(|poisoned| format!("sharded cache writer state was poisoned: {poisoned}"))?;
    let mut refs = Vec::with_capacity(shard_count);
    for (index, slot) in slots.into_iter().enumerate() {
        match slot {
            Some(Ok(shard)) => refs.push(shard),
            Some(Err(error)) => return Err(error),
            None => {
                // Claims are issued in index order and the first error stops
                // them, so an unclaimed shard means no worker could be spawned
                // for it (a thread limit): write it here rather than leave the
                // cache cold.
                let Some(range) = ranges.get(index) else {
                    return Err("classified cache shard range is out of bounds".to_string());
                };
                crate::analysis::cancellation::checkpoint()?;
                refs.push(write_shard(
                    key,
                    seams,
                    range,
                    index,
                    shard_count,
                    sharded_dir,
                    publication_id,
                )?);
            }
        }
    }
    Ok(refs)
}

/// The loader prefers a single entry over a manifest. A competing writer that rolls
/// back after parking can restore an older single entry after this writer's manifest
/// commit (a re-check after its `hard_link` usually catches that, so this is defence
/// in depth). Remove only an entry last written before this publication began: a
/// single entry a later writer published is newer and stays.
fn remove_single_entry_older_than(entry: &Path, started_at: std::time::SystemTime) {
    let Ok(modified) = std::fs::symlink_metadata(entry).and_then(|meta| meta.modified()) else {
        return;
    };
    if modified < started_at {
        let _ = std::fs::remove_file(entry);
    }
}

fn read_previous_manifest(
    cache: &RepoSeamFactCache,
    key: &RepoSeamCacheKey,
) -> Option<ShardedCacheManifest> {
    let bytes = crate::bounded_input::read_cache_file(cache.sharded_manifest_path(key)).ok()?;
    let manifest = codec::decode_sharded_manifest(&bytes).ok()?;
    // The digest is keyless, so it catches corruption, not a hostile writer; deletes
    // are bounded by only ever touching files under `g*/`.
    manifest.validate_integrity().ok()?;
    Some(manifest)
}

/// Generation directories a terminated or superseded writer left behind stay until they
/// are this old, so a concurrent writer's in-progress generation is not swept. A writer
/// stalled longer than this between creating its last shard and committing can lose its
/// generation; the loader checks every listed shard, so that is a cache miss, never wrong data.
const ORPHAN_GENERATION_GRACE: std::time::Duration = std::time::Duration::from_hours(1);

/// Remove `g*` generation directories under `sharded_dir` that the current manifest
/// does not reference and that have not been touched for `grace`. Any doubt (no
/// readable valid manifest, unreadable metadata, symlinks) keeps the directory.
fn sweep_orphan_generations(
    sharded_dir: &Path,
    now: std::time::SystemTime,
    grace: std::time::Duration,
) -> usize {
    let Ok(bytes) = crate::bounded_input::read_cache_file(sharded_dir.join("manifest.json")) else {
        return 0;
    };
    let Ok(manifest) = codec::decode_sharded_manifest(&bytes) else {
        return 0;
    };
    if manifest.validate_integrity().is_err() {
        return 0;
    }
    let referenced: std::collections::BTreeSet<&str> = manifest
        .shards
        .iter()
        .filter_map(|shard| shard.file.split('/').next())
        .collect();
    let Ok(entries) = std::fs::read_dir(sharded_dir) else {
        return 0;
    };
    let mut removed = 0;
    for entry in entries.flatten() {
        let name = entry.file_name();
        let Some(name) = name.to_str() else { continue };
        if !name.starts_with('g') || referenced.contains(name) {
            continue;
        }
        let path = entry.path();
        let Ok(meta) = std::fs::symlink_metadata(&path) else {
            continue;
        };
        if !meta.file_type().is_dir() {
            continue;
        }
        let old_enough = meta
            .modified()
            .ok()
            .and_then(|modified| now.duration_since(modified).ok())
            .is_some_and(|age| age >= grace);
        if old_enough && std::fs::remove_dir_all(&path).is_ok() {
            removed += 1;
        }
    }
    removed
}

fn remove_replaced_generation_files(
    sharded_dir: &Path,
    previous: &ShardedCacheManifest,
    retained_publication_id: &str,
) {
    let retained_prefix = format!("g{retained_publication_id}/");
    for shard in &previous.shards {
        // Only generation files are ours to delete; a listed manifest path is hostile.
        let in_generation_dir = shard
            .file
            .split_once('/')
            .is_some_and(|(dir, rest)| dir.starts_with('g') && !rest.is_empty());
        if shard.file.starts_with(&retained_prefix) || !in_generation_dir {
            continue;
        }
        if let Ok(path) = resolve_sharded_cache_file(sharded_dir, &shard.file) {
            if !has_no_symlinked_ancestor(sharded_dir, &path) {
                continue;
            }
            let _ = std::fs::remove_file(&path);
            if let Some(parent) = path.parent().filter(|parent| *parent != sharded_dir) {
                let _ = std::fs::remove_dir(parent);
            }
        }
    }
}

/// True when `root` and no directory between it and `path` (exclusive) is a
/// symlink, so a delete through `path` cannot leave the cache. An unreadable
/// component counts as unsafe: cleanup is best effort, so it skips.
fn has_no_symlinked_ancestor(root: &Path, path: &Path) -> bool {
    let Ok(relative) = path.strip_prefix(root) else {
        return false;
    };
    // The entry directory itself must be a real directory, or every descendant
    // check below would run inside the symlink target.
    match std::fs::symlink_metadata(root) {
        Ok(meta) if meta.file_type().is_dir() => {}
        _ => return false,
    }
    let mut current = root.to_path_buf();
    let mut components = relative.components().peekable();
    while let Some(component) = components.next() {
        // Defense in depth: the caller resolves the path, but a `..` or root
        // component must never reach a delete, including as the last component.
        if !matches!(component, Component::Normal(_)) {
            return false;
        }
        // The last component is the file itself; `remove_file` unlinks a symlink
        // there without following it.
        if components.peek().is_none() {
            return true;
        }
        current.push(component);
        match std::fs::symlink_metadata(&current) {
            Ok(meta) if meta.file_type().is_dir() => {}
            _ => return false,
        }
    }
    true
}

struct UnpublishedGeneration {
    dir: PathBuf,
    retain: bool,
}

impl UnpublishedGeneration {
    fn new(dir: PathBuf) -> Self {
        Self { dir, retain: false }
    }

    fn retain(&mut self) {
        self.retain = true;
    }
}

impl Drop for UnpublishedGeneration {
    fn drop(&mut self) {
        if !self.retain {
            let _ = std::fs::remove_dir_all(&self.dir);
        }
    }
}

struct ParkedSingleEntry {
    original: PathBuf,
    parked: PathBuf,
    manifest: PathBuf,
    manifest_at_park: Option<Vec<u8>>,
    restore: bool,
}

impl ParkedSingleEntry {
    fn park(
        original: PathBuf,
        manifest: PathBuf,
        publication_id: &str,
    ) -> Result<Option<Self>, String> {
        if !original.exists() {
            return Ok(None);
        }
        let manifest_at_park = match crate::bounded_input::read_cache_file(&manifest) {
            Ok(bytes) => Some(bytes),
            Err(err) if err.kind() == io::ErrorKind::NotFound => None,
            Err(err) => {
                return Err(format!(
                    "read sharded cache manifest before parking failed: {err}"
                ));
            }
        };
        let mut parked = original.clone().into_os_string();
        parked.push(format!(".parked-{publication_id}"));
        let parked = PathBuf::from(parked);
        std::fs::rename(&original, &parked)
            .map_err(|err| format!("park competing single classified cache entry failed: {err}"))?;
        Ok(Some(Self {
            original,
            parked,
            manifest,
            manifest_at_park,
            restore: true,
        }))
    }

    fn commit(&mut self) {
        self.restore = false;
        let _ = std::fs::remove_file(&self.parked);
    }

    fn manifest_unchanged_since_park(&self) -> bool {
        match crate::bounded_input::read_cache_file(&self.manifest) {
            Ok(bytes) => self.manifest_at_park.as_deref() == Some(bytes.as_slice()),
            Err(err) if err.kind() == io::ErrorKind::NotFound => self.manifest_at_park.is_none(),
            Err(_) => false,
        }
    }

    fn restore_if_uncontested(&self) {
        if !self.manifest_unchanged_since_park() {
            let _ = std::fs::remove_file(&self.parked);
            return;
        }
        match std::fs::hard_link(&self.parked, &self.original) {
            Ok(()) => {
                if !self.manifest_unchanged_since_park() {
                    let _ = std::fs::remove_file(&self.original);
                }
                let _ = std::fs::remove_file(&self.parked);
            }
            Err(err) if err.kind() == io::ErrorKind::AlreadyExists => {
                let _ = std::fs::remove_file(&self.parked);
            }
            Err(_) => {
                if self.original.exists() || !self.manifest_unchanged_since_park() {
                    let _ = std::fs::remove_file(&self.parked);
                    return;
                }
                let _ = std::fs::rename(&self.parked, &self.original);
                if !self.manifest_unchanged_since_park() {
                    let _ = std::fs::remove_file(&self.original);
                }
            }
        }
    }
}

impl Drop for ParkedSingleEntry {
    fn drop(&mut self) {
        if self.restore {
            self.restore_if_uncontested();
        }
    }
}

fn publication_id() -> String {
    static COUNTER: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    let seq = COUNTER.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|duration| duration.as_nanos())
        .unwrap_or(0);
    format!("{}-{nanos}-{seq}", std::process::id())
}

fn stream_checksummed_cache_file<T: Serialize>(
    path: PathBuf,
    label: &str,
    body: &T,
    payload_digest: String,
) -> Result<(), String> {
    crate::atomic_file::write_cache_streamed(&path, label, |file| {
        #[cfg(test)]
        if take_fail_next_fill() {
            return Err(io::Error::other("injected classified cache fill failure"));
        }
        super::note_integrity_envelope();
        let mut writer = BoundedBufWriter::new(file, CLASSIFIED_SEAM_CACHE_STORE_IO_BUFFER_BYTES);
        encode_checksummed_pretty_to_writer(body, payload_digest.clone(), &mut writer)
            .map_err(io::Error::other)?;
        writer.flush()
    })
}

fn checksummed_pretty_len<T: Serialize>(body: &T) -> Result<usize, String> {
    let mut counter = DiscardingCounter::default();
    encode_checksummed_pretty_to_writer(body, placeholder_payload_digest(), &mut counter)?;
    Ok(counter.count)
}

fn checksummed_pretty_fits<T: Serialize>(body: &T, ceiling: usize) -> Result<bool, String> {
    Ok(checksummed_pretty_len_within(body, ceiling)?.is_some())
}

/// The encoded length, or `None` once it passes `ceiling`, where encoding stops.
fn checksummed_pretty_len_within<T: Serialize>(
    body: &T,
    ceiling: usize,
) -> Result<Option<usize>, String> {
    checksummed_pretty_len_bounded(body, ceiling, None)
}

/// [`checksummed_pretty_len_within`] that also stops, with an error, once
/// `abort` is set.
fn checksummed_pretty_len_within_abortable<T: Serialize>(
    body: &T,
    ceiling: usize,
    abort: &std::sync::atomic::AtomicBool,
) -> Result<Option<usize>, String> {
    checksummed_pretty_len_bounded(body, ceiling, Some(abort))
}

fn checksummed_pretty_len_bounded<T: Serialize>(
    body: &T,
    ceiling: usize,
    abort: Option<&std::sync::atomic::AtomicBool>,
) -> Result<Option<usize>, String> {
    let mut counter = CeilingCounter {
        count: 0,
        ceiling,
        exceeded: false,
        abort,
    };
    match encode_checksummed_pretty_to_writer(body, placeholder_payload_digest(), &mut counter) {
        Ok(()) => Ok(Some(counter.count)),
        Err(_) if counter.exceeded => Ok(None),
        Err(err) => Err(err),
    }
}

#[derive(Default)]
struct DiscardingCounter {
    count: usize,
}

impl Write for DiscardingCounter {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        self.count = self.count.saturating_add(buf.len());
        Ok(buf.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

struct CeilingCounter<'a> {
    count: usize,
    ceiling: usize,
    exceeded: bool,
    abort: Option<&'a std::sync::atomic::AtomicBool>,
}

impl Write for CeilingCounter<'_> {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        if self
            .abort
            .is_some_and(|flag| flag.load(std::sync::atomic::Ordering::Acquire))
        {
            return Err(io::Error::other("encoding aborted"));
        }
        self.count = self.count.saturating_add(buf.len());
        #[cfg(test)]
        PLAN_ENCODE_HIGH_WATER.with(|water| water.set(water.get().max(self.count)));
        if self.count > self.ceiling {
            self.exceeded = true;
            return Err(io::Error::other("encoded size exceeds ceiling"));
        }
        Ok(buf.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

struct BoundedBufWriter<W: Write> {
    inner: W,
    buf: Vec<u8>,
    cap: usize,
    high_water: usize,
}

impl<W: Write> BoundedBufWriter<W> {
    fn new(inner: W, cap: usize) -> Self {
        let cap = cap.max(1);
        Self {
            inner,
            buf: Vec::with_capacity(cap),
            cap,
            high_water: 0,
        }
    }

    fn note_occupancy(&mut self) {
        self.high_water = self.high_water.max(self.buf.len());
        #[cfg(test)]
        STORE_IO_HIGH_WATER.with(|water| water.set(water.get().max(self.high_water)));
    }

    fn flush_buf(&mut self) -> io::Result<()> {
        if self.buf.is_empty() {
            return Ok(());
        }
        self.inner.write_all(&self.buf)?;
        self.buf.clear();
        Ok(())
    }
}

impl<W: Write> Write for BoundedBufWriter<W> {
    fn write(&mut self, data: &[u8]) -> io::Result<usize> {
        let mut offset = 0;
        while offset < data.len() {
            if self.buf.len() >= self.cap {
                self.flush_buf()?;
            }
            let space = self.cap.saturating_sub(self.buf.len());
            if space == 0 {
                return Err(io::Error::other(
                    "classified cache IO buffer has no capacity",
                ));
            }
            let take = (data.len() - offset).min(space);
            self.buf.extend_from_slice(
                data.get(offset..offset.saturating_add(take))
                    .ok_or_else(|| {
                        io::Error::other("classified cache IO slice is out of bounds")
                    })?,
            );
            offset = offset.saturating_add(take);
            self.note_occupancy();
        }
        Ok(data.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        self.flush_buf()?;
        self.inner.flush()
    }
}

#[derive(Serialize)]
struct BorrowedCacheEnvelope<'a> {
    schema_version: &'a str,
    analyzer_version: &'a str,
    workspace_root_hash: &'a str,
    files_content_hash: &'a str,
    cfg_features_hash: &'a str,
    config_hash: &'a str,
    test_intent_hash: &'a str,
    suppressions_hash: &'a str,
    workspace_manifests_hash: &'a str,
    lockfile_hash: &'a str,
    toolchain_hash: &'a str,
    #[serde(serialize_with = "super::related_test_table::serialize")]
    classified_seams: &'a [ClassifiedSeam],
    seam_limit_info: Option<&'a CachedSeamLimitInfo>,
    lexical_fallback_files: &'a [PathBuf],
}

#[derive(Serialize)]
struct BorrowedShardedEnvelope<'a> {
    sharded_cache_schema_version: &'a str,
    schema_version: &'a str,
    analyzer_version: &'a str,
    workspace_root_hash: &'a str,
    files_content_hash: &'a str,
    cfg_features_hash: &'a str,
    config_hash: &'a str,
    test_intent_hash: &'a str,
    suppressions_hash: &'a str,
    workspace_manifests_hash: &'a str,
    lockfile_hash: &'a str,
    toolchain_hash: &'a str,
    shard_index: usize,
    shard_count: usize,
    #[serde(serialize_with = "super::related_test_table::serialize")]
    classified_seams: &'a [ClassifiedSeam],
}

fn borrowed_cache_envelope<'a>(
    key: &'a RepoSeamCacheKey,
    seams: &'a [ClassifiedSeam],
    limit_info: Option<&'a CachedSeamLimitInfo>,
    lexical_fallback_files: &'a [PathBuf],
) -> BorrowedCacheEnvelope<'a> {
    BorrowedCacheEnvelope {
        schema_version: &key.schema_version,
        analyzer_version: &key.analyzer_version,
        workspace_root_hash: &key.workspace_root_hash,
        files_content_hash: &key.files_content_hash,
        cfg_features_hash: &key.cfg_features_hash,
        config_hash: &key.config_hash,
        test_intent_hash: &key.test_intent_hash,
        suppressions_hash: &key.suppressions_hash,
        workspace_manifests_hash: &key.workspace_manifests_hash,
        lockfile_hash: &key.lockfile_hash,
        toolchain_hash: &key.toolchain_hash,
        classified_seams: seams,
        seam_limit_info: limit_info,
        lexical_fallback_files,
    }
}

fn borrowed_shard_envelope<'a>(
    key: &'a RepoSeamCacheKey,
    shard_index: usize,
    shard_count: usize,
    seams: &'a [ClassifiedSeam],
) -> BorrowedShardedEnvelope<'a> {
    BorrowedShardedEnvelope {
        sharded_cache_schema_version: SHARDED_CLASSIFIED_SEAM_CACHE_SCHEMA_VERSION,
        schema_version: &key.schema_version,
        analyzer_version: &key.analyzer_version,
        workspace_root_hash: &key.workspace_root_hash,
        files_content_hash: &key.files_content_hash,
        cfg_features_hash: &key.cfg_features_hash,
        config_hash: &key.config_hash,
        test_intent_hash: &key.test_intent_hash,
        suppressions_hash: &key.suppressions_hash,
        workspace_manifests_hash: &key.workspace_manifests_hash,
        lockfile_hash: &key.lockfile_hash,
        toolchain_hash: &key.toolchain_hash,
        shard_index,
        shard_count,
        classified_seams: seams,
    }
}

impl RepoSeamFactCache {
    #[cfg(test)]
    pub(crate) fn store_classified_seams_with_record_and_byte_limits(
        &self,
        key: &RepoSeamCacheKey,
        seams: &[ClassifiedSeam],
        limit_info: Option<&CachedSeamLimitInfo>,
        record_limit: usize,
        byte_ceiling: usize,
    ) -> Result<CacheStoreStatus, String> {
        publish_classified_generation(
            self,
            key,
            seams,
            limit_info,
            &[],
            record_limit,
            byte_ceiling,
        )
    }

    #[cfg(test)]
    pub(crate) fn sharded_shard_path(
        &self,
        key: &RepoSeamCacheKey,
        index: usize,
    ) -> Result<PathBuf, String> {
        let bytes = crate::bounded_input::read_cache_file(self.sharded_manifest_path(key))
            .map_err(|err| format!("read sharded manifest for shard path: {err}"))?;
        let manifest = codec::decode_sharded_manifest(&bytes)?;
        let shard = manifest
            .shards
            .get(index)
            .ok_or_else(|| format!("sharded manifest has no shard {index}"))?;
        resolve_sharded_cache_file(&self.sharded_entry_dir(key), &shard.file)
    }
}

#[cfg(test)]
mod tests;

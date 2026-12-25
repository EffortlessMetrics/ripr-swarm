//! Process resource-cost observability (#5213).
//!
//! The opt-in latency trace family ([`LATENCY_TRACE_ENV`]) reports wall-clock
//! time only, so `ripr` could not falsify its own efficiency claims: "fast",
//! "bounded", "minimal working set" had no CPU or memory evidence behind
//! them. This module adds the missing observation and nothing else. It changes
//! no cost, no classification, no output document, and no exit code. (The
//! diagnostic report that consumes this receipt does change shape; see
//! `docs/OUTPUT_SCHEMA.md`.)
//!
//! ## What is observed
//!
//! One [`ResourceCostObservation`] of **this** `ripr` process, taken once
//! after the command has finished so the peak covers rendering and
//! serialization instead of stopping at the analysis boundary. It carries:
//!
//! * CPU time attributed to this process, split user/system, with the raw
//!   host value, the unit the host counted it in, and the rate used to reach
//!   milliseconds.
//! * Peak resident set size of this process, in bytes.
//! * The host identity (`host_os`, `host_arch`) and the observer scope, so a
//!   reader can tell these numbers belong to the analyzer and not to the
//!   harness that launched it.
//!
//! ## Honesty contract
//!
//! Every number is either observed or explicitly unavailable with a named
//! reason ([`ResourceMeasurement`], [`CpuCost`]). The two states are distinct
//! serialized shapes, so an unavailable observation cannot parse, render, or
//! aggregate as `0`, and nothing is silently omitted. A receipt that cannot be
//! serialized falls back to a hand-built body naming
//! [`ResourceUnavailableReason::ReceiptSerializationFailed`] for every number,
//! so it still parses and still reports nothing rather than disappearing.
//!
//! ## Platform support
//!
//! * **Linux** - observed. CPU time from `/proc/self/stat` `utime`+`stime`
//!   counted in `USER_HZ` clock ticks; peak resident set from
//!   `/proc/self/status` `VmHWM`. Both are plain file reads.
//! * **Windows** - observed. CPU time from
//!   `winsafe::HPROCESS::GetProcessTimes` (kernel time as system, user time as
//!   user, in 100-nanosecond intervals); peak resident set from
//!   `winsafe::HPROCESS::GetProcessMemoryInfo().PeakWorkingSetSize`, which the
//!   Windows API reports in bytes. Both are safe `fn` wrappers: the `unsafe`
//!   is inside `winsafe`, not here, which is what this crate's
//!   `unsafe_code = "forbid"` posture requires.
//! * **Every other target** - explicitly unavailable as
//!   [`ResourceUnavailableReason::PlatformNotSupported`]. No safe
//!   dependency-free per-process source is wired for those targets, and this
//!   crate does not add an FFI surface to manufacture one.
//!
//! Where a source exists but the read fails, the receipt says so with
//! [`ResourceUnavailableReason::SourceUnreadable`] (a file read) or
//! [`ResourceUnavailableReason::SourceQueryFailed`] (a platform query). It
//! never reports a capability as absent when it is present.
//!
//! A second line, `ripr_private_memory`, carries the memory the process owns
//! (Linux only, from `/proc/self/smaps`), which does not move with the page
//! cache as the peak does (#21259).
//!
//! ## Cost of the observation
//!
//! One bounded source read per metric, once per run, and one short JSON line
//! on stderr. With [`LATENCY_TRACE_ENV`] unset nothing is read and nothing is
//! printed, so default stdout JSON and default stderr are unchanged.

use serde::{Deserialize, Serialize};
use std::cell::RefCell;
use std::time::Duration;

/// The opt-in stderr trace switch this module owns. Presence enables
/// tracing; the value is never read, so `RIPR_REPO_EXPOSURE_LATENCY_TRACE=0`
/// still enables it - the same contract the phase trace already had.
pub(crate) const LATENCY_TRACE_ENV: &str = "RIPR_REPO_EXPOSURE_LATENCY_TRACE";

/// Prefix of the single-line resource-cost receipt on stderr.
pub(crate) const RESOURCE_COST_RECEIPT_PREFIX: &str = "ripr_resource_cost_receipt ";

/// Schema version of the emitted resource-cost receipt.
pub(crate) const RESOURCE_COST_SCHEMA_VERSION: &str = "0.1";

/// Prefix of the single-line private-memory reading on stderr. It is its own
/// line because the receipt's readers refuse a field they do not know.
pub(crate) const PRIVATE_MEMORY_PREFIX: &str = "ripr_private_memory ";

/// Schema version of the private-memory line.
pub(crate) const PRIVATE_MEMORY_SCHEMA_VERSION: &str = "0.1";

/// Attribution string on every receipt. The numbers are read from inside the
/// analyzed `ripr` process; no harness measures them on this process's behalf.
pub(crate) const RESOURCE_COST_OBSERVER_SCOPE: &str = "ripr_process_self";

/// Optional receipt-authentication token. A harness that scrapes receipts from
/// stderr sets this to a fresh random value per child; the receipt lines then
/// carry `token=<value>` after the receipt prefix, so a line that merely starts
/// with the receipt prefix (for example one injected through a hostile file
/// name in a diagnostic) is not trusted as machine data. Unset, or not 1-64
/// ASCII alphanumerics, the receipt keeps its original unauthenticated shape.
pub(crate) const RECEIPT_TOKEN_ENV: &str = "RIPR_REPO_EXPOSURE_LATENCY_RECEIPT_TOKEN";

/// The receipt line prefix for `prefix` (which ends in a space), carrying the
/// harness token when one was supplied.
pub(crate) fn authenticated_receipt_prefix(prefix: &str) -> String {
    receipt_prefix_with_token(prefix, std::env::var(RECEIPT_TOKEN_ENV).ok().as_deref())
}

fn receipt_prefix_with_token(prefix: &str, token: Option<&str>) -> String {
    match token.filter(|token| {
        (1..=64).contains(&token.len()) && token.bytes().all(|byte| byte.is_ascii_alphanumeric())
    }) {
        Some(token) => format!("{prefix}token={token} "),
        None => prefix.to_string(),
    }
}

/// Whether the opt-in trace family is enabled for this process.
pub(crate) fn latency_trace_enabled() -> bool {
    std::env::var_os(LATENCY_TRACE_ENV).is_some()
}

/// Emit one wall-clock phase line. The single owner of that line shape for
/// every analysis phase, so a new phase cannot invent a parallel spelling.
pub(crate) fn trace_latency_phase(phase: &str, status: &str, duration: Duration) {
    record_latency_phase(phase, status, duration);
    if latency_trace_enabled() {
        eprintln!("{}", latency_trace_line(phase, status, duration));
    }
}

/// One phase reported through [`trace_latency_phase`] while a recorder was
/// installed on the reporting thread.
#[derive(Clone, Debug)]
pub(crate) struct RecordedLatencyPhase {
    pub(crate) phase: String,
    pub(crate) status: String,
    pub(crate) duration: Duration,
}

thread_local! {
    static PHASE_RECORDER: RefCell<Option<Vec<RecordedLatencyPhase>>> =
        const { RefCell::new(None) };
}

fn record_latency_phase(phase: &str, status: &str, duration: Duration) {
    PHASE_RECORDER.with(|recorder| {
        if let Ok(mut slot) = recorder.try_borrow_mut()
            && let Some(phases) = slot.as_mut()
        {
            phases.push(RecordedLatencyPhase {
                phase: phase.to_string(),
                status: status.to_string(),
                duration,
            });
        }
    });
}

/// Run `work` and return the phases it reported on this thread. A consumer
/// such as `ripr pilot -v` reads the existing phase reports instead of
/// adding a parallel timer beside each one. The recorder is thread-local and
/// restored afterwards, so work on other threads is not seen and a nested
/// call keeps the outer recording intact.
pub(crate) fn record_latency_phases<T>(work: impl FnOnce() -> T) -> (T, Vec<RecordedLatencyPhase>) {
    /// Puts the outer recording back even if `work` unwinds.
    struct Restore(Option<Vec<RecordedLatencyPhase>>);
    impl Drop for Restore {
        fn drop(&mut self) {
            PHASE_RECORDER.with(|recorder| {
                recorder.replace(self.0.take());
            });
        }
    }

    let outer = PHASE_RECORDER.with(|recorder| recorder.replace(Some(Vec::new())));
    let _restore = Restore(outer);
    let result = work();
    let recorded = PHASE_RECORDER
        .with(|recorder| recorder.replace(None))
        .unwrap_or_default();
    (result, recorded)
}

/// The wall-clock phase line, named by callers that only render it. Crate
/// visible so a consumer's test can assert the exact wire shape without
/// reading stderr.
pub(crate) fn latency_trace_line(phase: &str, status: &str, duration: Duration) -> String {
    latency_trace_line_with_token(
        phase,
        status,
        duration,
        std::env::var(RECEIPT_TOKEN_ENV).ok().as_deref(),
    )
}

/// With a valid harness token the phase line reads
/// `ripr_repo_exposure_latency token=<t> phase=...`; without one it keeps its
/// original shape.
fn latency_trace_line_with_token(
    phase: &str,
    status: &str,
    duration: Duration,
    token: Option<&str>,
) -> String {
    let token = receipt_prefix_with_token("", token);
    format!(
        "ripr_repo_exposure_latency {token}phase={phase} status={status} duration_ms={}",
        duration.as_millis()
    )
}

/// Nearest-rank percentiles of a set of durations, in whole milliseconds
/// (#9575). Measurement only: the summary describes durations a caller
/// already paid; computing it changes no scheduling or result.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct DurationPercentiles {
    pub(crate) count: usize,
    pub(crate) p50_ms: u64,
    pub(crate) p90_ms: u64,
    pub(crate) p99_ms: u64,
    pub(crate) max_ms: u64,
    pub(crate) mean_ms: u64,
}

/// Summarize `durations` as nearest-rank percentiles. `None` for an empty
/// set, so an unmeasured phase cannot masquerade as all-zero percentiles.
pub(crate) fn duration_percentiles(durations: &[Duration]) -> Option<DurationPercentiles> {
    if durations.is_empty() {
        return None;
    }
    let mut sorted: Vec<Duration> = durations.to_vec();
    sorted.sort_unstable();
    let nearest_rank = |percent: u64| -> u64 {
        // ceil(percent / 100 * n), clamped to 1..=n, as a 1-based rank.
        let n = sorted.len() as u64;
        let rank = (percent * n).div_ceil(100).clamp(1, n);
        sorted[(rank - 1) as usize].as_millis() as u64
    };
    // Sum sub-millisecond precision before converting: truncating each
    // sample to whole ms first would understate the mean of fast seams.
    let total_ms: u128 = sorted.iter().map(|d| d.as_nanos()).sum::<u128>() / 1_000_000;
    Some(DurationPercentiles {
        count: sorted.len(),
        p50_ms: nearest_rank(50),
        p90_ms: nearest_rank(90),
        p99_ms: nearest_rank(99),
        max_ms: sorted[sorted.len() - 1].as_millis() as u64,
        mean_ms: (total_ms / sorted.len() as u128) as u64,
    })
}

/// Why a resource number is not a measurement.
///
/// Each variant names what actually went wrong, so a reader can tell an absent
/// observation from a zero one and can tell which defect to chase. No variant
/// claims a capability is missing when it is present: the read-failure reasons
/// say the attempt happened.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum ResourceUnavailableReason {
    /// This build wires no safe, dependency-free per-process source for the
    /// host platform, and this crate does not add an FFI surface to
    /// manufacture one.
    PlatformNotSupported,
    /// The platform's per-process counter was queried and the query failed.
    /// The capability is present; the read did not succeed.
    SourceQueryFailed,
    /// The documented source file could not be read at all.
    SourceUnreadable,
    /// The documented source file was read but the expected field was absent.
    SourceFieldMissing,
    /// The expected field was present but could not be interpreted as its
    /// documented unit, or the interpreted value does not fit this crate's
    /// reporting range. Reporting a saturated substitute would present a
    /// number that was never measured.
    SourceValueMalformed,
    /// The receipt itself could not be serialized. Every number is
    /// unavailable for this reason rather than the receipt disappearing.
    ReceiptSerializationFailed,
}

/// The unit a host counts per-process CPU time in, and the documented number
/// of those units per second.
///
/// The rate is a property of the named source, not a measurement of this
/// process, and it travels in the receipt so a reader can recompute the
/// millisecond fields from the raw source fields.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum CpuSourceUnit {
    /// Linux `/proc/self/stat` `utime` and `stime`, counted in `USER_HZ`
    /// clock ticks. `USER_HZ` is 100 on Linux (one tick is 10 ms), so 100
    /// source intervals per second.
    LinuxUserHzClockTicks,
    /// Windows `GetProcessTimes`, counted in 100-nanosecond intervals, so
    /// 10 000 000 intervals per second.
    WindowsHundredNanoseconds,
}

impl CpuSourceUnit {
    /// Source intervals per second for this unit.
    fn source_unit_per_second(self) -> u64 {
        match self {
            Self::LinuxUserHzClockTicks => 100,
            Self::WindowsHundredNanoseconds => 10_000_000,
        }
    }
}

/// CPU time attributed to this process, or the named reason it could not be.
///
/// User and kernel time come from one host source, so they are observed
/// together or not at all: a receipt that carried one without the other would
/// present a partial observation as a complete one.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
// `deny_unknown_fields` so a receipt that smuggles a number into the
// `unavailable` arm is refused rather than silently dropped, matching the
// xtask consumer's own strictness on the same wire shape.
#[serde(tag = "state", rename_all = "snake_case", deny_unknown_fields)]
pub(crate) enum CpuCost {
    /// Measured on this host, with the raw value and the rate kept so the
    /// millisecond fields are auditable rather than trusted.
    Observed {
        source_unit: CpuSourceUnit,
        source_unit_per_second: u64,
        user_source: u64,
        system_source: u64,
        user_ms: u64,
        system_ms: u64,
    },
    /// No usable per-process CPU reading here, with the reason named.
    Unavailable { reason: ResourceUnavailableReason },
}

impl CpuCost {
    /// Build an observed CPU cost, or refuse it when the conversion does not
    /// fit this crate's reporting range.
    ///
    /// Refusing beats saturating: `u64::MAX` inside an `Observed` arm would be
    /// a number this process never spent, presented as if it had.
    fn from_source(
        unit: CpuSourceUnit,
        user_source: u64,
        system_source: u64,
    ) -> Result<Self, ResourceUnavailableReason> {
        let source_unit_per_second = unit.source_unit_per_second();
        Ok(Self::Observed {
            source_unit: unit,
            source_unit_per_second,
            user_source,
            system_source,
            // Truncating the remainder keeps a sub-millisecond observation
            // visible as zero rather than rounding a cost up past what was
            // actually used.
            user_ms: source_to_ms(user_source, source_unit_per_second)?,
            system_ms: source_to_ms(system_source, source_unit_per_second)?,
        })
    }
}

fn source_to_ms(
    source: u64,
    source_unit_per_second: u64,
) -> Result<u64, ResourceUnavailableReason> {
    u128::from(source)
        .saturating_mul(1000)
        .checked_div(u128::from(source_unit_per_second.max(1)))
        .and_then(|value| u64::try_from(value).ok())
        .ok_or(ResourceUnavailableReason::SourceValueMalformed)
}

/// One resource number: measured, or explicitly unavailable.
///
/// The two states are separate serialized shapes, so an unavailable
/// observation cannot round-trip, render, or aggregate as `0`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
// `deny_unknown_fields` for the same reason as [`CpuCost`]: an unknown key
// beside a value is a producer defect that must not be read as agreement.
#[serde(tag = "state", rename_all = "snake_case", deny_unknown_fields)]
pub(crate) enum ResourceMeasurement {
    /// Measured on this process by the host's documented safe source.
    Observed { value: u64 },
    /// Not measured here, with the reason named.
    Unavailable { reason: ResourceUnavailableReason },
}

/// Field 14 (`utime`) and field 15 (`stime`), 1-indexed within the whole
/// `/proc/self/stat` line.
///
/// `comm` (field 2) is parenthesized and may itself contain spaces and
/// parentheses, so the remaining fields are counted from the last `)`. After
/// it, `state` is field 3, which puts `utime` at offset 11 and `stime` at
/// offset 12 - 13 fields in total.
#[cfg(any(target_os = "linux", test))]
const LINUX_STAT_CPU_FIELD_COUNT: usize = 13;

#[cfg(any(target_os = "linux", test))]
const LINUX_STAT_USER_TICK_OFFSET: usize = LINUX_STAT_CPU_FIELD_COUNT - 2;

/// Parse `utime` and `stime` clock ticks out of a `/proc/self/stat` body.
///
/// A pure function over the file text, so the Linux parse path is covered by
/// tests on any host, not only on the host that produces the file.
#[cfg(any(target_os = "linux", test))]
fn parse_cpu_source_ticks(text: &str) -> Result<(u64, u64), ResourceUnavailableReason> {
    let Some(closing_paren) = text.rfind(')') else {
        return Err(ResourceUnavailableReason::SourceValueMalformed);
    };
    let after_comm = text
        .get(closing_paren.saturating_add(1)..)
        .unwrap_or_default();
    let fields: Vec<&str> = after_comm.split_whitespace().collect();
    if fields.len() < LINUX_STAT_CPU_FIELD_COUNT {
        return Err(ResourceUnavailableReason::SourceFieldMissing);
    }
    match (
        fields[LINUX_STAT_USER_TICK_OFFSET].parse::<u64>(),
        fields[LINUX_STAT_USER_TICK_OFFSET + 1].parse::<u64>(),
    ) {
        (Ok(user), Ok(system)) => Ok((user, system)),
        _ => Err(ResourceUnavailableReason::SourceValueMalformed),
    }
}

#[cfg(any(target_os = "linux", test))]
const LINUX_STATUS_PEAK_RSS_FIELD: &str = "VmHWM:";

#[cfg(any(target_os = "linux", test))]
const LINUX_STATUS_VALUE_UNIT: &str = "kB";

#[cfg(any(target_os = "linux", test))]
const BYTES_PER_KIBIBYTE: u64 = 1024;

/// Parse peak resident set bytes out of a `/proc/self/status` body.
///
/// `VmHWM` is the kernel's own high-water mark for this process's resident
/// set, reported in kibibytes. A pure function over the file text, so the
/// Linux parse path is covered by tests on any host.
#[cfg(any(target_os = "linux", test))]
fn parse_peak_resident_source_bytes(text: &str) -> Result<u64, ResourceUnavailableReason> {
    let Some(line) = text
        .lines()
        .find(|line| line.starts_with(LINUX_STATUS_PEAK_RSS_FIELD))
    else {
        return Err(ResourceUnavailableReason::SourceFieldMissing);
    };
    let rest = line
        .get(LINUX_STATUS_PEAK_RSS_FIELD.len()..)
        .unwrap_or_default();
    let mut parts = rest.split_whitespace();
    let (Some(amount), Some(unit), None) = (parts.next(), parts.next(), parts.next()) else {
        return Err(ResourceUnavailableReason::SourceValueMalformed);
    };
    if unit != LINUX_STATUS_VALUE_UNIT {
        return Err(ResourceUnavailableReason::SourceValueMalformed);
    }
    let kibibytes = amount
        .parse::<u64>()
        .map_err(|_not_a_count| ResourceUnavailableReason::SourceValueMalformed)?;
    kibibytes
        .checked_mul(BYTES_PER_KIBIBYTE)
        .ok_or(ResourceUnavailableReason::SourceValueMalformed)
}

/// Sum the anonymous resident bytes of the mappings that no file backs in a
/// `/proc/self/smaps` body: heap, stack and zero-initialized statics.
///
/// The resident set also counts pages of the program file, and how many of
/// those are resident depends on the page cache, not on the process (#21259).
/// A page of the file that the loader relocated is private too, but it grows
/// with the program's size and is left out with the rest of the file.
#[cfg(any(target_os = "linux", test))]
fn parse_private_anonymous_bytes(text: &str) -> Result<u64, ResourceUnavailableReason> {
    let mut in_file: Option<bool> = None;
    let mut kibibytes = 0u64;
    let mut read = false;
    for line in text.lines() {
        let mut parts = line.split_whitespace();
        let Some(first) = parts.next() else {
            continue;
        };
        if first == "Anonymous:" {
            let backed = in_file.ok_or(ResourceUnavailableReason::SourceValueMalformed)?;
            let (Some(amount), Some(LINUX_STATUS_VALUE_UNIT)) = (parts.next(), parts.next()) else {
                return Err(ResourceUnavailableReason::SourceValueMalformed);
            };
            let amount = amount
                .parse::<u64>()
                .map_err(|_not_a_count| ResourceUnavailableReason::SourceValueMalformed)?;
            read = true;
            if !backed {
                kibibytes = kibibytes
                    .checked_add(amount)
                    .ok_or(ResourceUnavailableReason::SourceValueMalformed)?;
            }
        } else if !first.ends_with(':') {
            // `address perms offset device inode [path]`; inode 0 is no file.
            let inode = parts
                .nth(3)
                .ok_or(ResourceUnavailableReason::SourceValueMalformed)?;
            in_file = Some(inode != "0");
        }
    }
    if !read {
        return Err(ResourceUnavailableReason::SourceFieldMissing);
    }
    kibibytes
        .checked_mul(BYTES_PER_KIBIBYTE)
        .ok_or(ResourceUnavailableReason::SourceValueMalformed)
}

/// Memory this process owns now, in bytes.
#[cfg(target_os = "linux")]
fn private_anonymous_source() -> Result<u64, ResourceUnavailableReason> {
    let text = std::fs::read_to_string("/proc/self/smaps")
        .map_err(|_unreadable| ResourceUnavailableReason::SourceUnreadable)?;
    parse_private_anonymous_bytes(&text)
}

#[cfg(not(target_os = "linux"))]
fn private_anonymous_source() -> Result<u64, ResourceUnavailableReason> {
    Err(ResourceUnavailableReason::PlatformNotSupported)
}

/// This host's per-process CPU source: the unit, then user and kernel values
/// in that unit.
#[cfg(target_os = "linux")]
fn cpu_source() -> Result<(CpuSourceUnit, u64, u64), ResourceUnavailableReason> {
    let text = std::fs::read_to_string("/proc/self/stat")
        .map_err(|_unreadable| ResourceUnavailableReason::SourceUnreadable)?;
    let (user_source, system_source) = parse_cpu_source_ticks(&text)?;
    Ok((
        CpuSourceUnit::LinuxUserHzClockTicks,
        user_source,
        system_source,
    ))
}

/// This host's per-process peak resident set, in bytes.
#[cfg(target_os = "linux")]
fn peak_resident_source() -> Result<u64, ResourceUnavailableReason> {
    let text = std::fs::read_to_string("/proc/self/status")
        .map_err(|_unreadable| ResourceUnavailableReason::SourceUnreadable)?;
    parse_peak_resident_source_bytes(&text)
}

/// This host's per-process CPU source, from the safe `winsafe` wrappers.
///
/// `GetProcessTimes` returns `(creation, exit, kernel, user)`. Kernel time is
/// the system figure and user time is the user figure; both are 100-nanosecond
/// intervals. `HPROCESS::GetCurrentProcess()` returns the pseudo-handle for
/// this process and must not be closed.
#[cfg(target_os = "windows")]
fn cpu_source() -> Result<(CpuSourceUnit, u64, u64), ResourceUnavailableReason> {
    let (_creation, _exit, kernel, user) = winsafe::HPROCESS::GetCurrentProcess()
        .GetProcessTimes()
        .map_err(|_query_failed| ResourceUnavailableReason::SourceQueryFailed)?;
    Ok((
        CpuSourceUnit::WindowsHundredNanoseconds,
        u64::from(user),
        u64::from(kernel),
    ))
}

/// This host's per-process peak resident set, in bytes.
///
/// `PeakWorkingSetSize` is already in bytes; no kibibyte conversion applies on
/// this path.
#[cfg(target_os = "windows")]
fn peak_resident_source() -> Result<u64, ResourceUnavailableReason> {
    let counters = winsafe::HPROCESS::GetCurrentProcess()
        .GetProcessMemoryInfo()
        .map_err(|_query_failed| ResourceUnavailableReason::SourceQueryFailed)?;
    Ok(counters.PeakWorkingSetSize as u64)
}

#[cfg(not(any(target_os = "linux", target_os = "windows")))]
fn cpu_source() -> Result<(CpuSourceUnit, u64, u64), ResourceUnavailableReason> {
    Err(ResourceUnavailableReason::PlatformNotSupported)
}

#[cfg(not(any(target_os = "linux", target_os = "windows")))]
fn peak_resident_source() -> Result<u64, ResourceUnavailableReason> {
    Err(ResourceUnavailableReason::PlatformNotSupported)
}

/// CPU time of this process, or the named reason it could not be read.
pub(crate) fn observe_cpu_cost() -> CpuCost {
    let (unit, user_source, system_source) = match cpu_source() {
        Ok(source) => source,
        Err(reason) => return CpuCost::Unavailable { reason },
    };
    match CpuCost::from_source(unit, user_source, system_source) {
        Ok(observed) => observed,
        Err(reason) => CpuCost::Unavailable { reason },
    }
}

/// Peak resident set size of this process in bytes, or the named reason it
/// could not be read.
pub(crate) fn observe_peak_resident_bytes() -> ResourceMeasurement {
    match peak_resident_source() {
        Ok(value) => ResourceMeasurement::Observed { value },
        Err(reason) => ResourceMeasurement::Unavailable { reason },
    }
}

/// One resource-cost observation of this process.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct ResourceCostObservation {
    pub(crate) schema_version: String,
    /// Always [`RESOURCE_COST_OBSERVER_SCOPE`]. Carried as data so a consumer
    /// that never sees the documentation still knows whose cost these are.
    pub(crate) observer: String,
    pub(crate) observer_pid: u32,
    pub(crate) host_os: String,
    pub(crate) host_arch: String,
    pub(crate) cpu: CpuCost,
    pub(crate) peak_resident_bytes: ResourceMeasurement,
}

impl ResourceCostObservation {
    /// Observe this process now.
    pub(crate) fn observe() -> Self {
        Self {
            schema_version: RESOURCE_COST_SCHEMA_VERSION.to_string(),
            observer: RESOURCE_COST_OBSERVER_SCOPE.to_string(),
            observer_pid: std::process::id(),
            host_os: std::env::consts::OS.to_string(),
            host_arch: std::env::consts::ARCH.to_string(),
            cpu: observe_cpu_cost(),
            peak_resident_bytes: observe_peak_resident_bytes(),
        }
    }

    /// Serialize the receipt body: the text after [`RESOURCE_COST_RECEIPT_PREFIX`].
    fn to_receipt_json(&self) -> Result<String, String> {
        serde_json::to_string(self).map_err(|error| error.to_string())
    }
}

/// Parse a receipt body back into an observation.
///
/// The producer never reads its own receipt, so this exists to pin the wire
/// contract: the same derive pair that writes the line must read it back
/// unchanged, which is what makes the round trip a real discriminator rather
/// than a self-confirming serialize check. The xtask consumer parses the same
/// wire shape with its own independent mirror type, so a drift on either side
/// of the contract is caught rather than silently accepted.
#[cfg(test)]
fn parse_resource_cost_receipt(body: &str) -> Result<ResourceCostObservation, String> {
    let observation: ResourceCostObservation = serde_json::from_str(body)
        .map_err(|error| format!("parse resource-cost receipt: {error}"))?;
    if observation.schema_version != RESOURCE_COST_SCHEMA_VERSION {
        return Err(format!(
            "unsupported resource-cost schema_version `{}`",
            observation.schema_version
        ));
    }
    Ok(observation)
}

/// Emit this run's resource cost on stderr when the trace family is enabled.
///
/// With [`LATENCY_TRACE_ENV`] unset this reads nothing and prints nothing, so
/// stdout JSON and default stderr stay byte-identical.
pub(crate) fn emit_run_resource_cost() {
    if !latency_trace_enabled() {
        return;
    }
    let observation = ResourceCostObservation::observe();
    match observation.to_receipt_json() {
        Ok(body) => eprintln!(
            "{}{body}",
            authenticated_receipt_prefix(RESOURCE_COST_RECEIPT_PREFIX)
        ),
        // The observation cannot be serialized. Emit a hand-built body that
        // names why, so the line still parses and still reports no number
        // rather than disappearing.
        Err(_) => eprintln!(
            "{}{}",
            authenticated_receipt_prefix(RESOURCE_COST_RECEIPT_PREFIX),
            receipt_serialization_failed_body(
                std::process::id(),
                std::env::consts::OS,
                std::env::consts::ARCH
            )
        ),
    }
}

/// Emit the memory this process owns at the end of the run, when the trace
/// family is enabled. Unlike the receipt's peak it does not follow the page
/// cache; memory given back before the end is not in it.
pub(crate) fn emit_run_private_memory() {
    if !latency_trace_enabled() {
        return;
    }
    let reading = match private_anonymous_source() {
        Ok(value) => ResourceMeasurement::Observed { value },
        Err(reason) => ResourceMeasurement::Unavailable { reason },
    };
    eprintln!(
        "{}{}",
        authenticated_receipt_prefix(PRIVATE_MEMORY_PREFIX),
        serde_json::json!({
            "schema_version": PRIVATE_MEMORY_SCHEMA_VERSION,
            "private_anonymous_bytes": reading,
        })
    );
}

/// The receipt body emitted when the observation itself cannot be serialized.
///
/// Hand-built rather than re-serialized, so this path cannot itself fail: the
/// deepest fallback must not depend on the serializer that already failed.
/// Every number is [`ResourceUnavailableReason::ReceiptSerializationFailed`].
///
/// `host_os` and `host_arch` are `std::env::consts` values: compile-time
/// identifiers, so they need no JSON string escaping here.
fn receipt_serialization_failed_body(observer_pid: u32, host_os: &str, host_arch: &str) -> String {
    let unavailable = r#""state":"unavailable","reason":"receipt_serialization_failed""#;
    // Concatenated rather than joined with a `\` line continuation, which
    // `ra_ap_syntax` - the parser `check-public-api` uses to walk this crate's
    // module tree - does not accept inside a string literal.
    [
        format!(r#"{{"schema_version":"{RESOURCE_COST_SCHEMA_VERSION}","#),
        format!(r#""observer":"{RESOURCE_COST_OBSERVER_SCOPE}","#),
        format!(r#""observer_pid":{observer_pid},"#),
        format!(r#""host_os":"{host_os}","host_arch":"{host_arch}","#),
        format!(r#""cpu":{{{unavailable}}},"#),
        format!(r#""peak_resident_bytes":{{{unavailable}}}}}"#),
    ]
    .concat()
}

#[cfg(test)]
mod tests;

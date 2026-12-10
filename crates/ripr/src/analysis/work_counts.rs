//! Process-wide counts of real (not memoized) source parses (#17484).
//!
//! Wall time cannot be judged per change on a shared runner, and the worst
//! recent slowdowns were parse explosions: a zod `check` started 23,669
//! TypeScript parse workers (#10925), and a cargo warm check ran 2,813 Rust
//! parses for 873 distinct sources (#9794). Every earlier parse counter was a
//! test-only, thread-local cell, so none of them could see a whole `ripr`
//! run, whose analysis spreads over rayon and parse-worker threads.
//!
//! These are relaxed atomic counters at each language's parse choke point.
//! They change no analysis, no output and no exit code. They are printed only
//! as one end-of-run `ripr_work_counts` stderr line, and only when the opt-in
//! [`LATENCY_TRACE_ENV`](super::resource_cost::LATENCY_TRACE_ENV) family is
//! enabled, beside the `ripr_resource_cost_receipt` line.
//!
//! What is counted, and what is not:
//!
//! * `rust_file_parses`: calls that reach the uncached rust-analyzer parse
//!   (memo misses, and every parse of a file over the memo's size bound).
//!   `rust_syntax_parses` counts the edition parses those calls ran (a file
//!   that fails the current edition is parsed again as 2021, and maybe 2015).
//!   A handful of snippet parses outside that function are not counted.
//! * `typescript_parse_jobs`: `parse_on_worker` calls past the nesting budget.
//!   Each normally runs one oxc parse; parses outside `parse_on_worker`
//!   (a few discovery and snippet parses) are not counted.
//! * `typescript_parse_workers_started`: large-stack parse worker threads
//!   started. One per calling thread is the design; a worker retires after
//!   ten idle seconds, so a long run can start a few more.
//! * `python_module_parses`: full-module parses through the shared Python
//!   module parser. Snippet and body parses outside it are not counted.
//! * `evidence_seams_evaluated`: seams whose test-grip evidence was
//!   evaluated (#18584). A refresh that evaluated every seam in the
//!   repository instead of the changed ones is the regression this counts.
//! * `repo_seams_total` and `repo_seam_default_cut_lifted`: the repo-wide
//!   seam-limit fact the producer computed, so a reader can tell a
//!   repository inside the widening band from one outside it without
//!   assuming either (#18584).
//!
//! The counters are process-wide and never reset, so a long-lived server
//! (LSP, MCP) reports cumulative counts at exit.

use std::sync::atomic::{AtomicU8, AtomicU64, Ordering};

use serde::Serialize;

/// Prefix of the single-line work-count receipt on stderr.
pub(crate) const WORK_COUNTS_PREFIX: &str = "ripr_work_counts ";

/// Schema version of the emitted work-count line.
pub(crate) const WORK_COUNTS_SCHEMA_VERSION: &str = "0.2";

static RUST_FILE_PARSES: AtomicU64 = AtomicU64::new(0);
static RUST_SYNTAX_PARSES: AtomicU64 = AtomicU64::new(0);
static TYPESCRIPT_PARSE_JOBS: AtomicU64 = AtomicU64::new(0);
static TYPESCRIPT_PARSE_WORKERS_STARTED: AtomicU64 = AtomicU64::new(0);
static PYTHON_MODULE_PARSES: AtomicU64 = AtomicU64::new(0);
static EVIDENCE_SEAMS_EVALUATED: AtomicU64 = AtomicU64::new(0);
static REPO_SEAMS_TOTAL: AtomicU64 = AtomicU64::new(0);
/// `0` when no producer published the seam-limit fact, `1` when it did.
static REPO_SEAM_FACT_PUBLISHED: AtomicU8 = AtomicU8::new(0);
/// `0` when the published fact says the default cut stood, `1` when it was
/// lifted. Read only when [`REPO_SEAM_FACT_PUBLISHED`] is set.
static REPO_SEAM_DEFAULT_CUT_LIFTED: AtomicU8 = AtomicU8::new(0);

fn bump(counter: &AtomicU64) {
    counter.fetch_add(1, Ordering::Relaxed);
}

/// One call reached the uncached Rust file parse.
pub(crate) fn record_rust_file_parse() {
    bump(&RUST_FILE_PARSES);
}

/// One rust-analyzer `SourceFile::parse` ran inside the uncached parse.
pub(crate) fn record_rust_syntax_parse() {
    bump(&RUST_SYNTAX_PARSES);
}

/// One TypeScript parse job passed the nesting budget and will run.
#[cfg(feature = "lang-typescript")]
pub(crate) fn record_typescript_parse_job() {
    bump(&TYPESCRIPT_PARSE_JOBS);
}

/// One TypeScript parse worker thread was started.
#[cfg(feature = "lang-typescript")]
pub(crate) fn record_typescript_parse_worker_started() {
    bump(&TYPESCRIPT_PARSE_WORKERS_STARTED);
}

/// One full Python module parse passed the nesting budget and ran.
#[cfg(feature = "lang-python")]
pub(crate) fn record_python_module_parse() {
    bump(&PYTHON_MODULE_PARSES);
}

/// Test-grip evidence was evaluated for `count` seams (#18584).
pub(crate) fn record_evidence_seams_evaluated(count: usize) {
    EVIDENCE_SEAMS_EVALUATED.fetch_add(count as u64, Ordering::Relaxed);
}

/// The repo-wide seam-limit fact the producer computed (#18584): how many
/// seams the repository holds, and whether the built-in default cut was
/// lifted for it. `lifted` is the producer's own judgment, not this
/// receipt's.
pub(crate) fn record_repo_seam_limit(total: usize, lifted: bool) {
    REPO_SEAMS_TOTAL.store(total as u64, Ordering::Relaxed);
    REPO_SEAM_DEFAULT_CUT_LIFTED.store(u8::from(lifted), Ordering::Relaxed);
    REPO_SEAM_FACT_PUBLISHED.store(1, Ordering::Relaxed);
}

/// The counts so far in this process.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
pub(crate) struct WorkCounts {
    pub(crate) schema_version: &'static str,
    pub(crate) rust_file_parses: u64,
    pub(crate) rust_syntax_parses: u64,
    pub(crate) typescript_parse_jobs: u64,
    pub(crate) typescript_parse_workers_started: u64,
    pub(crate) python_module_parses: u64,
    /// Seams whose test-grip evidence was evaluated (#18584).
    pub(crate) evidence_seams_evaluated: u64,
    /// The repository's seam total, when a producer published it (#18584).
    pub(crate) repo_seams_total: Option<u64>,
    /// Whether the built-in default seam cut was lifted for that repository
    /// (#18584). `None` when no producer published the fact.
    pub(crate) repo_seam_default_cut_lifted: Option<bool>,
}

impl WorkCounts {
    pub(crate) fn observe() -> Self {
        let read = |counter: &AtomicU64| counter.load(Ordering::Relaxed);
        let published = REPO_SEAM_FACT_PUBLISHED.load(Ordering::Relaxed) == 1;
        Self {
            schema_version: WORK_COUNTS_SCHEMA_VERSION,
            rust_file_parses: read(&RUST_FILE_PARSES),
            rust_syntax_parses: read(&RUST_SYNTAX_PARSES),
            typescript_parse_jobs: read(&TYPESCRIPT_PARSE_JOBS),
            typescript_parse_workers_started: read(&TYPESCRIPT_PARSE_WORKERS_STARTED),
            python_module_parses: read(&PYTHON_MODULE_PARSES),
            evidence_seams_evaluated: read(&EVIDENCE_SEAMS_EVALUATED),
            repo_seams_total: published.then(|| read(&REPO_SEAMS_TOTAL)),
            repo_seam_default_cut_lifted: published
                .then(|| REPO_SEAM_DEFAULT_CUT_LIFTED.load(Ordering::Relaxed) == 1),
        }
    }

    /// The JSON body of the stderr line. The struct holds only integers and a
    /// static string, so serialization cannot fail in practice; a failure is
    /// still reported as a named body rather than a silent zero.
    fn body(&self) -> String {
        serde_json::to_string(self).unwrap_or_else(|_| {
            format!(
                r#"{{"schema_version":"{WORK_COUNTS_SCHEMA_VERSION}","unavailable":"receipt_serialization_failed"}}"#
            )
        })
    }
}

/// Emit this run's work counts on stderr when the trace family is enabled.
/// With the trace unset this prints nothing, so default output is unchanged.
pub(crate) fn emit_run_work_counts() {
    if !super::resource_cost::latency_trace_enabled() {
        return;
    }
    eprintln!(
        "{}{}",
        super::resource_cost::authenticated_receipt_prefix(WORK_COUNTS_PREFIX),
        WorkCounts::observe().body()
    );
}

#[cfg(test)]
mod tests;

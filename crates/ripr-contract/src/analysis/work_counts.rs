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
//! [`LATENCY_TRACE_ENV`](super::trace_env::LATENCY_TRACE_ENV) family is
//! enabled, beside the `ripr_resource_cost_receipt` line.
//!
//! What is counted, and what is not:
//!
//! * `rust_file_parses`: calls that reach the uncached rust-analyzer parse
//!   (memo misses, and every parse of a file over the memo's size bound).
//!   `rust_syntax_parses` counts the edition parses those calls ran (a file
//!   that fails the current edition is parsed again as 2021, and maybe 2015).
//!   A handful of snippet parses outside that function are not counted.
//! * `rust_text_bytes_read`: bytes of text those parses read, plus the bytes
//!   read by the Rust comment and string mask (memo misses) and by the
//!   name-scope walks of a whole file. A count of passes cannot tell
//!   a snippet from a file; this grows with the square of a test file when a
//!   pass over the file runs once per test (#15185, #21393). Other whole-file
//!   passes are not counted.
//! * `typescript_parse_jobs`: `parse_on_worker` calls past the nesting budget.
//!   Each normally runs one oxc parse; parses outside `parse_on_worker`
//!   (a few discovery and snippet parses) are not counted.
//! * `typescript_parse_workers_started`: large-stack parse worker threads
//!   started. One per calling thread is the design; a worker retires after
//!   ten idle seconds, so a long run can start a few more.
//! * `python_module_parses`: calls that miss (or, over its per-text cap,
//!   bypass) the per-thread Python module parse memo and reach the parser.
//!   Snippet and body parses outside it are not counted.
//! * `python_text_bytes_read`: bytes of text those parses read, plus the bytes
//!   read by the passes over a whole Python file that are not parses: the lex
//!   for strings that cross a line, the module-constant scan for writes to
//!   the module namespace and the name walk of the unrelated-patch reach. A count of
//!   parses cannot tell a snippet from a file; this grows with file size
//!   times changed lines when such a pass runs once per changed line
//!   (#20592). Other whole-file passes are not counted.
//! * `evidence_seams_evaluated`: seams handed to a test-grip evidence pass,
//!   summed over passes. A repo-wide reclassification (the per-edit rerun
//!   `ripr_refresh` once did, #17051) shows as this count reaching the
//!   repository's seam total instead of the changed seams.
//! * `compact_evidence_seams_evaluated`: seams classified by the compact
//!   (badge/count) path, which runs without an evidence pass.
//! * `repo_seam_cuts_lifted` and `repo_seam_total_max`: repository seam-limit
//!   facts whose built-in default cut was lifted because the total is within
//!   the repair ceiling, and the largest unique seam total such a fact
//!   counted. They let a guard prove its subject sits in that band.
//! * `process_text_memo_hits` and `process_assertion_reading_hits`: per-file
//!   readings a long-lived server answered from memory instead of reading
//!   the text again: the exact-text memos of the index passes, and the
//!   whole-file assertion readings (#13754, #21685). Zero in a process that
//!   did not enable them, such as a one-shot command.
//!
//! The counters are process-wide and never reset, so a long-lived server
//! (LSP, MCP) reports cumulative counts at exit.

use std::sync::atomic::{AtomicU64, Ordering};

use serde::Serialize;

/// Prefix of the single-line work-count receipt on stderr.
pub const WORK_COUNTS_PREFIX: &str = "ripr_work_counts ";

/// Schema version of the emitted work-count line.
pub const WORK_COUNTS_SCHEMA_VERSION: &str = "0.1";

static RUST_FILE_PARSES: AtomicU64 = AtomicU64::new(0);
static RUST_SYNTAX_PARSES: AtomicU64 = AtomicU64::new(0);
static RUST_TEXT_BYTES_READ: AtomicU64 = AtomicU64::new(0);
static TYPESCRIPT_PARSE_JOBS: AtomicU64 = AtomicU64::new(0);
static TYPESCRIPT_PARSE_WORKERS_STARTED: AtomicU64 = AtomicU64::new(0);
static PYTHON_MODULE_PARSES: AtomicU64 = AtomicU64::new(0);
static PYTHON_TEXT_BYTES_READ: AtomicU64 = AtomicU64::new(0);
static EVIDENCE_SEAMS_EVALUATED: AtomicU64 = AtomicU64::new(0);
static COMPACT_EVIDENCE_SEAMS_EVALUATED: AtomicU64 = AtomicU64::new(0);
static REPO_SEAM_CUTS_LIFTED: AtomicU64 = AtomicU64::new(0);
static REPO_SEAM_TOTAL_MAX: AtomicU64 = AtomicU64::new(0);
static PROCESS_TEXT_MEMO_HITS: AtomicU64 = AtomicU64::new(0);
static PROCESS_ASSERTION_READING_HITS: AtomicU64 = AtomicU64::new(0);
static EMITTED: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

fn bump(counter: &AtomicU64) {
    counter.fetch_add(1, Ordering::Relaxed);
}

/// One call reached the uncached Rust file parse.
pub fn record_rust_file_parse() {
    bump(&RUST_FILE_PARSES);
}

/// One rust-analyzer `SourceFile::parse` ran inside the uncached parse.
pub fn record_rust_syntax_parse() {
    bump(&RUST_SYNTAX_PARSES);
}

/// One pass over `bytes` bytes of Rust text: a parse, a mask or a name-scope
/// walk.
pub fn record_rust_text_read(bytes: usize) {
    RUST_TEXT_BYTES_READ.fetch_add(u64::try_from(bytes).unwrap_or(u64::MAX), Ordering::Relaxed);
}

/// One TypeScript parse job passed the nesting budget and will run.
#[cfg(feature = "lang-typescript")]
pub fn record_typescript_parse_job() {
    bump(&TYPESCRIPT_PARSE_JOBS);
}

/// One TypeScript parse worker thread was started.
#[cfg(feature = "lang-typescript")]
pub fn record_typescript_parse_worker_started() {
    bump(&TYPESCRIPT_PARSE_WORKERS_STARTED);
}

/// One Python module parse missed or bypassed the memo, passed the nesting
/// budget and ran.
#[cfg(feature = "lang-python")]
pub fn record_python_module_parse() {
    bump(&PYTHON_MODULE_PARSES);
}

/// One pass over `bytes` bytes of Python text: a parse, a string lex, a
/// namespace-write scan or a reach name walk.
#[cfg(feature = "lang-python")]
pub fn record_python_text_read(bytes: usize) {
    PYTHON_TEXT_BYTES_READ.fetch_add(u64::try_from(bytes).unwrap_or(u64::MAX), Ordering::Relaxed);
}

/// `n` seams were handed to one test-grip evidence pass.
pub fn record_evidence_seams_evaluated(n: usize) {
    EVIDENCE_SEAMS_EVALUATED.fetch_add(u64::try_from(n).unwrap_or(u64::MAX), Ordering::Relaxed);
}

/// One seam was classified by the compact (badge/count) evidence path,
/// which runs without an `EvidencePass` and so is not in
/// `evidence_seams_evaluated`.
pub fn record_compact_evidence_seam_evaluated() {
    bump(&COMPACT_EVIDENCE_SEAMS_EVALUATED);
}

/// A repository seam-limit fact counted `total` unique seams; `lifted` when
/// the built-in default cut was lifted because the total sits within the
/// repair ceiling (#17051). Lets a test prove its subject is in that band
/// from the producer instead of from its own arithmetic.
pub fn record_repo_seam_limit_fact(total: usize, lifted: bool) {
    REPO_SEAM_TOTAL_MAX.fetch_max(u64::try_from(total).unwrap_or(u64::MAX), Ordering::Relaxed);
    if lifted {
        bump(&REPO_SEAM_CUTS_LIFTED);
    }
}

/// A long-lived server answered one index-pass reading from its exact-text
/// memo.
pub fn record_process_text_memo_hit() {
    bump(&PROCESS_TEXT_MEMO_HITS);
}

/// A long-lived server answered one whole-file assertion reading from memory.
pub fn record_process_assertion_reading_hit() {
    bump(&PROCESS_ASSERTION_READING_HITS);
}

/// The counts so far in this process.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
pub struct WorkCounts {
    /// Schema version of the emitted line.
    pub schema_version: &'static str,
    /// Uncached rust-analyzer file parses.
    pub rust_file_parses: u64,
    /// Edition parses those file parses ran.
    pub rust_syntax_parses: u64,
    /// Bytes of Rust text parsed, masked or walked for name scopes.
    pub rust_text_bytes_read: u64,
    /// TypeScript parse jobs past the nesting budget.
    pub typescript_parse_jobs: u64,
    /// Large-stack TypeScript parse worker threads started.
    pub typescript_parse_workers_started: u64,
    /// Python module parses that missed or bypassed the memo.
    pub python_module_parses: u64,
    /// Bytes of Python text parsed, lexed for strings or scanned whole.
    pub python_text_bytes_read: u64,
    /// Seams handed to a test-grip evidence pass, summed over passes.
    pub evidence_seams_evaluated: u64,
    /// Seams classified by the compact path.
    pub compact_evidence_seams_evaluated: u64,
    /// Repository seam-limit facts whose default cut was lifted.
    pub repo_seam_cuts_lifted: u64,
    /// Largest unique seam total such a fact recorded.
    pub repo_seam_total_max: u64,
    /// Index-pass readings a long-lived server answered from memory.
    pub process_text_memo_hits: u64,
    /// Whole-file assertion readings a long-lived server answered from memory.
    pub process_assertion_reading_hits: u64,
}

impl WorkCounts {
    /// Read every counter as it stands now.
    pub fn observe() -> Self {
        let read = |counter: &AtomicU64| counter.load(Ordering::Relaxed);
        Self {
            schema_version: WORK_COUNTS_SCHEMA_VERSION,
            rust_file_parses: read(&RUST_FILE_PARSES),
            rust_syntax_parses: read(&RUST_SYNTAX_PARSES),
            rust_text_bytes_read: read(&RUST_TEXT_BYTES_READ),
            typescript_parse_jobs: read(&TYPESCRIPT_PARSE_JOBS),
            typescript_parse_workers_started: read(&TYPESCRIPT_PARSE_WORKERS_STARTED),
            python_module_parses: read(&PYTHON_MODULE_PARSES),
            python_text_bytes_read: read(&PYTHON_TEXT_BYTES_READ),
            evidence_seams_evaluated: read(&EVIDENCE_SEAMS_EVALUATED),
            compact_evidence_seams_evaluated: read(&COMPACT_EVIDENCE_SEAMS_EVALUATED),
            repo_seam_cuts_lifted: read(&REPO_SEAM_CUTS_LIFTED),
            repo_seam_total_max: read(&REPO_SEAM_TOTAL_MAX),
            process_text_memo_hits: read(&PROCESS_TEXT_MEMO_HITS),
            process_assertion_reading_hits: read(&PROCESS_ASSERTION_READING_HITS),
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
/// At most one line per process: `ripr mcp` reached through the CLI shell
/// passes both the MCP and the CLI emit points.
pub fn emit_run_work_counts() {
    if !super::trace_env::latency_trace_enabled() || EMITTED.swap(true, Ordering::Relaxed) {
        return;
    }
    eprintln!(
        "{}{}",
        super::trace_env::authenticated_receipt_prefix(WORK_COUNTS_PREFIX),
        WorkCounts::observe().body()
    );
}

#[cfg(test)]
mod tests;

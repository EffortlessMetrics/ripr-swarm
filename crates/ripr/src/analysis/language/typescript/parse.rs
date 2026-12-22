//! Parsing utilities for the TypeScript preview adapter.
//!
//! Every oxc parse in this adapter runs through [`parse_on_worker`]:
//!
//! 1. A cheap single-pass nesting scan estimates the deepest expression
//!    nesting in the source before any parse is attempted (issue #4101).
//!    Sources past [`PARSE_NESTING_BUDGET`] are refused with a typed
//!    `expression_nesting_budget` static-limit reason instead of being
//!    parsed, so no input can abort the process and every refusal carries
//!    the same `unsupported_syntax` disclosure contract as a parser error.
//! 2. Accepted sources are parsed on a dedicated worker thread with a large
//!    explicit stack ([`PARSE_WORKER_STACK_BYTES`]), so the recursive oxc
//!    parser no longer depends on the caller's (often 1 MiB) stack. The
//!    budget stays far below the worker's own measured overflow depth, so
//!    inputs under the budget keep parsing — including deep but legitimate
//!    files that previously aborted the process. A parse requested from
//!    inside a parse worker (a literal mask or a re-parse while facts are
//!    derived) runs inline on that worker's stack, up to
//!    [`MAX_INLINE_PARSE_DEPTH`] stacked parses (#13908).

use super::*;
use crate::domain::EvidenceState;

/// Stack size for the dedicated parse worker thread.
///
/// The oxc 0.130 parser is recursive-descent; its recursion depth is bounded
/// only by the thread stack it runs on. The main thread's stack is small and
/// platform-dependent (1 MiB on Windows), where paren nesting around 400
/// already aborts the process (issue #4101). A dedicated worker with an
/// explicit 256 MiB stack lifts the practical overflow depth to the tens of
/// thousands under Windows debug builds (the worst frame sizes observed for
/// this fix; release builds recurse further per stack byte). The reservation
/// is address-space only: the worker touches pages as the parse actually
/// recurses. The fact loop's lookahead (`fact_prefetch`) runs a few workers
/// at once, each holding its own reservation.
pub(crate) const PARSE_WORKER_STACK_BYTES: usize = 256 * 1024 * 1024;

/// Maximum estimated expression nesting depth accepted for a parse.
///
/// Justification (issue #4101):
///
/// - Abort floor: on the unguarded main-thread path, paren nesting of 350
///   parsed cleanly and 400 aborted on Windows debug (1 MiB stack); unary
///   `!` / `await` chains and ternary chains aborted around n≈2000 there.
///   The budget sits above every historically aborting input, so those
///   inputs are now refused with a typed disclosure instead of being parsed
///   on a small stack.
/// - Headroom: the 256 MiB worker still parses nesting far beyond the
///   budget (measured on Windows debug; see the `parse_depth_tests` module),
///   so the budget is a disclosed safety envelope far below the worker's
///   own overflow depth, not the worker's limit.
/// - Real-world code: expression nesting beyond a few dozen levels is
///   dominated by iterative binary/member chains, which do not count toward
///   the estimate; recursive paren/ternary/unary nesting at 2000+ levels is
///   generated/minified pathology, not reviewable source.
pub(crate) const PARSE_NESTING_BUDGET: usize = 2_000;

/// Typed refusal when the worker thread cannot be spawned.
const PARSE_WORKER_UNAVAILABLE: &str =
    "static limit parse_worker_unavailable: TypeScript parse worker thread could not start";

/// Typed refusal when the worker thread died (for example an oxc panic).
const PARSE_WORKER_FAILED: &str = "static limit parse_worker_failed: TypeScript parse worker thread failed; syntax facts unavailable";

/// Whether `reason` (an `Err` from [`parse_on_worker`]) means the worker thread
/// could not run, which depends on the environment rather than on the source.
/// The nesting-budget refusal is deterministic and returns false.
pub(crate) fn is_worker_failure(reason: &str) -> bool {
    reason == PARSE_WORKER_FAILED || is_worker_unavailable(reason)
}

/// Whether `reason` means the worker thread could not be started at all: an
/// environment failure, unlike a worker panic, which follows from the source.
pub(crate) fn is_worker_unavailable(reason: &str) -> bool {
    reason.starts_with(PARSE_WORKER_UNAVAILABLE)
}

pub(crate) fn parse_error_reason(file: &Path, source: &str) -> Option<String> {
    parse_on_worker(file, source, |file, source, allocator| {
        let ret = Parser::new(allocator, source, source_type_for(file)).parse();
        if ret.errors.is_empty() {
            None
        } else {
            // Include the first parser message so the limitation is actionable
            // ("1 parser error(s): Unexpected token") instead of a bare count.
            // oxc diagnostics implement Display as their message text.
            Some(format!(
                "{} parser error(s): {}",
                ret.errors.len(),
                ret.errors[0]
            ))
        }
    })
    .unwrap_or_else(Some)
}

pub(crate) fn parse_limit_for_file<'a>(
    file: &Path,
    limits: &'a [TypeScriptParseLimit],
) -> Option<&'a TypeScriptParseLimit> {
    let changed_file = normalized_path(file);
    limits
        .iter()
        .find(|limit| normalized_path(&limit.file) == changed_file)
}

/// Capping reasons for a `static_unknown` preview finding with no extracted
/// owner or related test (#10700): the discriminator is not established.
fn unmodeled_confidence_basis() -> Vec<crate::domain::ConfidenceCap> {
    crate::domain::ConfidenceCap::for_preview(
        &ExposureClass::StaticUnknown,
        &crate::domain::ConfidenceBasisInputs {
            has_related_test: false,
            has_heuristic_related_test: false,
            strong_oracle_present: false,
            boundary_input_matched: true,
        },
    )
}

pub(crate) fn unsupported_syntax_finding(
    file: &Path,
    line: usize,
    line_text: &str,
    limit: &TypeScriptParseLimit,
) -> Finding {
    let id_path: String = file
        .display()
        .to_string()
        .chars()
        .map(|c| if c == '/' || c == '\\' { '_' } else { c })
        .collect();
    let unsup_probe_id = fingerprint_probe_id(
        "probe",
        &id_path,
        "typescript_preview_unsupported_syntax",
        "",
        &normalize_expression(line_text),
        1,
    );
    let probe = Probe {
        before_condition: None,
        id: unsup_probe_id.clone(),
        location: SourceLocation::new(file.to_string_lossy().as_ref(), line, 1),
        owner: None,
        family: ProbeFamily::StaticUnknown,
        delta: DeltaKind::Unknown,
        before: None,
        after: Some(line_text.to_string()),
        expression: line_text.to_string(),
        expected_sinks: Vec::new(),
        required_oracles: Vec::new(),
    };
    let summary = format!(
        "TypeScript preview parser could not build syntax facts for `{}`: {}",
        normalized_path(file),
        limit.reason
    );
    let stage = StageEvidence::new(StageState::Unknown, Confidence::Low, &summary);
    let missing = format!(
        "Static limit `unsupported_syntax`: malformed TypeScript/JavaScript prevented syntax-first owner, test, and probe extraction for `{}`. Repair route: fix or isolate the unsupported syntax before relying on repair guidance.",
        normalized_path(file)
    );
    let why_not_actionable = format!(
        "static limit `unsupported_syntax` prevents bounded TypeScript repair guidance: {}",
        limit.reason
    );
    let repair_route =
        "fix or isolate the unsupported syntax before relying on repair guidance".to_string();
    let recommended = "TypeScript preview advisory: static limit `unsupported_syntax`; Repair route: fix or isolate the unsupported syntax before relying on repair guidance; no actionable repair packet is emitted.".to_string();
    // Resolved from the probe's own delta evidence (#3281) before the probe
    // moves into the finding.
    let source_currentness = crate::domain::SourceCurrentness::from_probe_delta(
        probe.before.as_deref(),
        probe.after.as_deref(),
    );

    Finding {
        analysis_scope: crate::domain::AnalysisScope::Diff,
        confidence_basis: unmodeled_confidence_basis(),
        id: probe.id.0.clone(),
        canonical_gap: None,
        probe,
        class: ExposureClass::StaticUnknown,
        ripr: RiprEvidence {
            reach: stage.clone(),
            infect: stage.clone(),
            propagate: stage.clone(),
            reveal: RevealEvidence {
                observe: stage.clone(),
                discriminate: stage,
            },
        },
        confidence: 0.2,
        evidence: vec![
            format!("static_limit unsupported_syntax: {}", limit.reason),
            format!("gap_state: {}", EvidenceState::StaticLimitation.as_str()),
            "actionability_category: unsupported_syntax".to_string(),
            format!("why_not_actionable: {why_not_actionable}"),
            format!("repair_route: {repair_route}"),
            "evidence_needed_to_promote: resolve the named static limit and re-run TypeScript preview evidence extraction".to_string(),
            typescript_raw_evidence_ref(
                file,
                line,
                None,
                &unsup_probe_id.0,
            ),
        ],
        missing: vec![
            missing,
            format!(
                "TypeScript preview actionability `static_limitation` / `unsupported_syntax`: {why_not_actionable}. Repair route: {repair_route}"
            ),
        ],
        flow_sinks: Vec::new(),
        activation: Default::default(),
        stop_reasons: vec![StopReason::StaticProbeUnknown],
        related_tests_matched_total: None,
        related_tests: Vec::new(),
        recommended_next_step: Some(recommended),
        language: Some(output_language_for(file)),
        language_status: Some(LanguageStatus::Preview),
        owner_kind: None,
        static_limit_kind: Some(StaticLimitKind::UnsupportedSyntax),
        changed_sink: None,
        observed_sink: None,
        oracle_alignment: None,
        alignment_reason: None,
        superseded_alignment_reason: None,
        source_currentness,
        base_line: None,
    }
}

/// A `static_unknown` finding for a changed runtime enum member (#9436).
///
/// The owner extractor indexes no enum, so the classifier yields nothing for
/// `High = 2,` -> `High = 3,` and the edit would read as silence. Whether any
/// test observes the member's numeric value is not statically known, so the
/// honest verdict is limited, never exposed and never actionable.
pub(crate) fn enum_member_finding(
    file: &Path,
    line: usize,
    line_text: &str,
    identity: &str,
) -> Finding {
    let id_path: String = normalized_path(file)
        .to_string()
        .chars()
        .map(|c| if c == '/' || c == '\\' { '_' } else { c })
        .collect();
    let probe_id = fingerprint_probe_id(
        "probe",
        &id_path,
        "typescript_preview_enum_member",
        // Enum::Member keeps identical member text in two enums apart without
        // tying the id to a source line.
        identity,
        &normalize_expression(line_text),
        1,
    );
    let probe = Probe {
        before_condition: None,
        id: probe_id.clone(),
        location: SourceLocation::new(file.to_string_lossy().as_ref(), line, 1),
        owner: None,
        family: ProbeFamily::StaticUnknown,
        delta: DeltaKind::Unknown,
        before: None,
        after: Some(line_text.to_string()),
        expression: line_text.to_string(),
        expected_sinks: Vec::new(),
        required_oracles: Vec::new(),
    };
    let summary = format!(
        "TypeScript preview does not index enum members, so no test relation is known for `{}`",
        normalized_path(file)
    );
    let stage = StageEvidence::new(StageState::Unknown, Confidence::Low, &summary);
    let why_not_actionable = "static limit `typescript_owner_extraction_partial` (enum declaration): the changed enum member has no extracted owner, so whether a test observes its value is not statically known".to_string();
    let repair_route =
        "add or strengthen a test that reads the changed member's value, then re-run".to_string();
    let source_currentness = crate::domain::SourceCurrentness::from_probe_delta(
        probe.before.as_deref(),
        probe.after.as_deref(),
    );
    Finding {
        analysis_scope: crate::domain::AnalysisScope::Diff,
        confidence_basis: unmodeled_confidence_basis(),
        id: probe.id.0.clone(),
        canonical_gap: None,
        probe,
        class: ExposureClass::StaticUnknown,
        ripr: RiprEvidence {
            reach: stage.clone(),
            infect: stage.clone(),
            propagate: stage.clone(),
            reveal: RevealEvidence {
                observe: stage.clone(),
                discriminate: stage,
            },
        },
        confidence: 0.2,
        evidence: vec![
            "static_limit typescript_owner_extraction_partial: enum member".to_string(),
            format!("gap_state: {}", EvidenceState::StaticLimitation.as_str()),
            "actionability_category: owner_shape_unextracted".to_string(),
            format!("why_not_actionable: {why_not_actionable}"),
            format!("repair_route: {repair_route}"),
            "evidence_needed_to_promote: extract enum members as owners, then re-run TypeScript preview evidence".to_string(),
            typescript_raw_evidence_ref(file, line, None, &probe_id.0),
        ],
        missing: vec![format!(
            "Static limit `typescript_owner_extraction_partial`: {why_not_actionable}. Repair route: {repair_route}"
        )],
        flow_sinks: Vec::new(),
        activation: Default::default(),
        stop_reasons: vec![StopReason::StaticProbeUnknown],
        related_tests_matched_total: None,
        related_tests: Vec::new(),
        recommended_next_step: Some(format!(
            "TypeScript preview advisory: {why_not_actionable}; no actionable repair packet is emitted."
        )),
        language: Some(output_language_for(file)),
        language_status: Some(LanguageStatus::Preview),
        owner_kind: None,
        static_limit_kind: None,
        changed_sink: None,
        observed_sink: None,
        oracle_alignment: None,
        alignment_reason: None,
        superseded_alignment_reason: None,
        source_currentness,
        base_line: None,
    }
}

/// Parses stacked on one parse worker (its own plus inline ones) before a
/// further nested parse is handed to that worker's own parse worker. The
/// adapter nests at most one parse inside another (a mask or re-parse inside fact extraction), so 2
/// covers every real call while keeping at most two budget-bounded parses on
/// one stack, which holds tens of thousands of levels.
const MAX_INLINE_PARSE_DEPTH: usize = 2;

thread_local! {
    /// Parses active on this thread: 0 off a parse worker, 1 on a fresh
    /// worker, more for parses run inline on it.
    static PARSE_WORKER_DEPTH: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

/// `Some(previous depth)` when this thread is a parse worker with room for
/// one more inline parse, which is now counted.
fn enter_inline_parse() -> Option<usize> {
    PARSE_WORKER_DEPTH.with(|depth| {
        let current = depth.get();
        (1..MAX_INLINE_PARSE_DEPTH).contains(&current).then(|| {
            depth.set(current + 1);
            current
        })
    })
}

fn leave_inline_parse(previous: usize) {
    PARSE_WORKER_DEPTH.with(|depth| depth.set(previous));
}

/// Parse `source` for `file` behind the nesting budget and the large-stack
/// worker thread, then run `analyze` over the parsed program inside the
/// worker. Returns `Err` with a typed static-limit reason when the budget
/// refuses the source or the worker cannot run; `Ok` otherwise.
pub(crate) fn parse_on_worker<T, F>(file: &Path, source: &str, analyze: F) -> Result<T, String>
where
    F: FnOnce(&Path, &str, &Allocator) -> T + Send + 'static,
    T: Send + 'static,
{
    if let Some(estimated) = nesting_over_budget(source, source_may_contain_jsx(file)) {
        return Err(nesting_budget_refusal_reason(estimated));
    }
    crate::analysis::work_counts::record_typescript_parse_job();
    #[cfg(test)]
    let job_sink = parse_job_sink::record();
    #[cfg(test)]
    let injection_owner = std::thread::current().id();
    // #13908: a parse requested from inside a parse worker (a literal mask or
    // a re-parse of a rewritten source while facts are derived) already runs
    // on a large worker stack. It runs inline there instead of starting one
    // more 256 MiB thread; a panic still becomes the same typed failure.
    if let Some(depth) = enter_inline_parse() {
        let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            #[cfg(test)]
            injected_worker_panic::fire(injection_owner, file);
            let allocator = Allocator::default();
            analyze(file, source, &allocator)
        }));
        leave_inline_parse(depth);
        return result.map_err(|_panic| PARSE_WORKER_FAILED.to_string());
    }
    let owned_file = file.to_path_buf();
    let owned_source = source.to_string();
    let (reply, outcome) = std::sync::mpsc::channel();
    let job: WorkerJob = Box::new(move |retired: &std::sync::Mutex<bool>| {
        #[cfg(test)]
        let _sink = parse_job_sink::enter(job_sink);
        let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            #[cfg(test)]
            injected_worker_panic::fire(injection_owner, &owned_file);
            let allocator = Allocator::default();
            analyze(&owned_file, &owned_source, &allocator)
        }));
        if result.is_err() {
            // Retire before replying: the caller's next parse must see this
            // worker as gone and start a fresh one.
            retire(retired);
        }
        // The caller may have gone; a lost reply has no one to tell.
        let _ = reply.send(result.map_err(|_panic| ()));
    });
    PARSE_WORKER
        .with(|slot| slot.borrow_mut().submit(job))
        .map_err(|err| format!("{PARSE_WORKER_UNAVAILABLE}: {err}"))?;
    match outcome.recv() {
        Ok(Ok(value)) => Ok(value),
        _ => Err(PARSE_WORKER_FAILED.to_string()),
    }
}

/// One unit of work for a parse worker. It marks the worker retired (before
/// it replies) when the parse panicked, so the next job starts on a fresh
/// thread.
type WorkerJob = Box<dyn FnOnce(&std::sync::Mutex<bool>) + Send>;

/// How long an idle parse worker keeps its stack before it exits. A worker
/// belongs to one calling thread (so rayon parallelism is unchanged); the
/// bound keeps a long-running LSP or MCP process from holding a touched
/// 256 MiB stack per analysis thread forever.
const PARSE_WORKER_IDLE: std::time::Duration = std::time::Duration::from_secs(10);

struct WorkerLink {
    jobs: std::sync::mpsc::Sender<WorkerJob>,
    /// Set by the worker, under the lock, when it retires; submission checks
    /// it under the same lock, so a job is either run or returned.
    retired: std::sync::Arc<std::sync::Mutex<bool>>,
}

#[derive(Default)]
struct ParseWorkerSlot(Option<WorkerLink>);

thread_local! {
    /// This calling thread's reusable parse worker (one 256 MiB-stack thread
    /// reused across parses instead of one spawn per parse). Dropping the
    /// slot (calling thread exit) closes the channel and the worker exits.
    static PARSE_WORKER: std::cell::RefCell<ParseWorkerSlot> =
        std::cell::RefCell::new(ParseWorkerSlot::default());
}

impl ParseWorkerSlot {
    /// Hand `job` to this thread's worker, starting a fresh one when there is
    /// none, when it retired (idle or after a panic), or when it is gone.
    /// `Err` is the thread-spawn failure text.
    fn submit(&mut self, mut job: WorkerJob) -> Result<(), String> {
        if let Some(link) = &self.0 {
            // Send under the retire lock: the worker retires under the same
            // lock, so the job is either queued for a live worker or comes
            // back here unrun.
            if let Ok(retired) = link.retired.lock()
                && !*retired
            {
                match link.jobs.send(job) {
                    Ok(()) => return Ok(()),
                    Err(std::sync::mpsc::SendError(returned)) => job = returned,
                }
            }
            self.0 = None;
        }
        let (jobs, inbox) = std::sync::mpsc::channel::<WorkerJob>();
        let retired = std::sync::Arc::new(std::sync::Mutex::new(false));
        let worker_retired = std::sync::Arc::clone(&retired);
        // Queue the first job before the worker exists, so its idle timeout
        // cannot retire it before the job arrives. The receiver is alive
        // here, so this send cannot fail; a spawn failure drops the job unrun.
        jobs.send(job)
            .map_err(|_send_error| "parse worker exited at start".to_string())?;
        std::thread::Builder::new()
            .name("ripr-ts-oxc-parse".to_string())
            .stack_size(PARSE_WORKER_STACK_BYTES)
            .spawn(move || {
                PARSE_WORKER_DEPTH.with(|depth| depth.set(1));
                parse_worker_loop(&inbox, &worker_retired);
            })
            .map_err(|error| error.to_string())?;
        crate::analysis::work_counts::record_typescript_parse_worker_started();
        self.0 = Some(WorkerLink { jobs, retired });
        Ok(())
    }
}

fn parse_worker_loop(
    inbox: &std::sync::mpsc::Receiver<WorkerJob>,
    retired: &std::sync::Mutex<bool>,
) {
    let is_retired = || retired.lock().map(|flag| *flag).unwrap_or(true);
    loop {
        match inbox.recv_timeout(PARSE_WORKER_IDLE) {
            Ok(job) => {
                job(retired);
                if is_retired() {
                    return;
                }
            }
            Err(std::sync::mpsc::RecvTimeoutError::Timeout) => {
                // Retire under the lock the submitter holds while sending, so a
                // job racing the timeout is run, not dropped.
                let Ok(mut flag) = retired.lock() else { return };
                match inbox.try_recv() {
                    Ok(job) => {
                        drop(flag);
                        job(retired);
                        if is_retired() {
                            return;
                        }
                    }
                    Err(_) => {
                        *flag = true;
                        return;
                    }
                }
            }
            Err(std::sync::mpsc::RecvTimeoutError::Disconnected) => return,
        }
    }
}

fn retire(retired: &std::sync::Mutex<bool>) {
    if let Ok(mut flag) = retired.lock() {
        *flag = true;
    }
}

/// Test-only fault injection (#11132): a panic on the parse worker for an
/// armed file path, raised before the caller's analysis closure runs, so a
/// test drives the production join-and-disclose path with the same thread
/// death an oxc or AST-consumer panic produces. Keyed by the initiating
/// thread and path; its identity is passed explicitly to the parse worker so
/// overlapping analyses on different test threads cannot affect each other.
#[cfg(test)]
#[path = "parse/injected_worker_panic_tests.rs"]
pub(crate) mod injected_worker_panic;

/// Test-only count of the parse jobs one test thread caused, including the
/// parses its worker runs inline. The production counter
/// (`work_counts::record_typescript_parse_job`) is process-wide, so under
/// `cargo test` parallel test threads inflate any delta read from it
/// (#19665). A sink installed by [`parse_job_sink::count`] is bumped at the
/// same site and carried onto the worker for the job's duration.
#[cfg(test)]
pub(crate) mod parse_job_sink {
    use std::cell::RefCell;
    use std::sync::Arc;
    use std::sync::atomic::{AtomicU64, Ordering};

    type Sink = Option<Arc<AtomicU64>>;

    thread_local! {
        static SINK: RefCell<Sink> = const { RefCell::new(None) };
    }

    /// Bump this thread's sink, if any, and return it for the worker.
    pub(crate) fn record() -> Sink {
        let sink = SINK.with(|slot| slot.borrow().clone());
        if let Some(counter) = &sink {
            counter.fetch_add(1, Ordering::Relaxed);
        }
        sink
    }

    /// Restores the thread's previous sink when dropped.
    pub(crate) struct Entered(Sink);

    impl Drop for Entered {
        fn drop(&mut self) {
            let previous = self.0.take();
            SINK.with(|slot| *slot.borrow_mut() = previous);
        }
    }

    /// Install `sink` on this thread (a parse worker running a job).
    pub(crate) fn enter(sink: Sink) -> Entered {
        Entered(SINK.with(|slot| slot.replace(sink)))
    }

    /// Run `f` with a fresh sink and return its result with the parse jobs it
    /// caused on this thread and on the workers it used.
    pub(crate) fn count<R>(f: impl FnOnce() -> R) -> (R, u64) {
        let counter = Arc::new(AtomicU64::new(0));
        let entered = enter(Some(Arc::clone(&counter)));
        let value = f();
        drop(entered);
        (value, counter.load(Ordering::Relaxed))
    }
}

/// Typed `expression_nesting_budget` static-limit reason for a source whose
/// estimated nesting depth is over [`PARSE_NESTING_BUDGET`].
fn nesting_budget_refusal_reason(estimated: usize) -> String {
    format!(
        "static limit expression_nesting_budget: estimated expression nesting depth {estimated} exceeds the {PARSE_NESTING_BUDGET}-level parse budget; parse refused to avoid a parser stack overflow"
    )
}

/// `Some(estimated_depth)` when the cheap nesting scan estimates the source
/// over [`PARSE_NESTING_BUDGET`], else `None`.
fn nesting_over_budget(source: &str, jsx: bool) -> Option<usize> {
    let estimated = max_expression_nesting_estimate_with(source, jsx);
    (estimated > PARSE_NESTING_BUDGET).then_some(estimated)
}

/// Whether `file` can hold JSX elements (`.ts`/`.mts`/`.cts` cannot, so a
/// `<Type>value` assertion there is never an element).
fn source_may_contain_jsx(file: &Path) -> bool {
    !matches!(
        file.extension().and_then(|ext| ext.to_str()),
        Some("ts" | "mts" | "cts")
    )
}

/// What the last significant identifier/number word was, so regex-vs-division
/// and prefix-operator decisions can see keywords instead of only bytes.
#[derive(Clone, Copy, PartialEq, Eq)]
enum LastWord {
    None,
    /// `await` / `typeof` / `void` / `delete` / `new`.
    PrefixOperator,
    /// Keywords that put a following `/` into expression position
    /// (`return`, `case`, `throw`, ...).
    ExpressionKeyword,
    Operand,
}

/// Estimate the deepest expression nesting in `source` with a single
/// left-to-right byte scan (issue #4101).
///
/// The scan is a lexical approximation, not a parse. It tracks three
/// contributors that all add recursive-descent frames in the oxc parser and
/// returns the maximum of their running sum:
///
/// - bracket depth: `(`, `[`, `{`;
/// - open ternary chain: `?` conditionals not yet closed by their `:`
///   (object-literal / type-annotation colons can pop a ternary early,
///   which under-counts; the bracket terms keep those sources covered);
/// - prefix-operator run: consecutive `!`/`~`, prefix `+`/`-`, and prefix
///   `await`/`typeof`/`void`/`delete`/`new` with no operand between them;
/// - open JSX elements (only when `jsx`): a `<` in expression position
///   followed by a name or `>` opens one, `</` and `/>` close one; and every
///   template interpolation `${` adds a level like a bracket does.
///
/// Long binary/member chains are iterative in the parser and contribute
/// nothing. Line/block comments, string and template literals, and regex
/// literals are skipped so their contents cannot inflate the estimate; the
/// regex-vs-division choice uses the standard expression-position heuristic,
/// and a regex that never terminates on its line falls back to code.
#[cfg(test)]
pub(crate) fn max_expression_nesting_estimate(source: &str) -> usize {
    max_expression_nesting_estimate_with(source, true)
}

/// [`max_expression_nesting_estimate`] with JSX element counting selected by
/// `jsx` (off for plain TypeScript files, where `<T>x` is a type assertion).
pub(crate) fn max_expression_nesting_estimate_with(source: &str, jsx: bool) -> usize {
    #[derive(Clone, Copy, PartialEq, Eq)]
    enum Mode {
        Code,
        Template,
        LineComment,
        BlockComment,
        Str(u8),
        Regex { in_class: bool },
    }

    fn is_word_byte(byte: u8) -> bool {
        byte.is_ascii_alphanumeric() || byte == b'_' || byte == b'$' || byte >= 0x80
    }

    let mut mode = Mode::Code;
    // Brace depth recorded when each template interpolation `${` opened; a
    // `}` that brings the depth back to the recorded value closes it.
    let mut interpolations: Vec<usize> = Vec::new();
    let mut depth: usize = 0;
    let mut ternary_open: usize = 0;
    let mut unary_run: usize = 0;
    let mut jsx_open: usize = 0;
    // Open `<` run (type arguments and chained comparisons: `a<a<a<..`,
    // `Array<Array<..`), which oxc parses recursively. `>` closes one; the run
    // resets at statement, list and block boundaries.
    let mut angle_run: usize = 0;
    // Right-nested chains `() => () => ..` and `a ? b : a ? b : ..` balance
    // their brackets and ternary markers, yet the parser recurses once per link.
    let mut right_run: usize = 0;
    let mut max_estimate: usize = 0;
    let mut last_word = LastWord::None;
    // Last significant byte inside code, for the position heuristics.
    // `None` means start of input.
    let mut prev: Option<u8> = None;

    let bytes = source.as_bytes();
    let mut index = 0usize;
    while index < bytes.len() {
        let byte = bytes[index];
        match mode {
            Mode::LineComment => {
                if byte == b'\n' {
                    mode = Mode::Code;
                }
            }
            Mode::BlockComment => {
                if byte == b'*' && bytes.get(index + 1) == Some(&b'/') {
                    index += 1;
                    mode = Mode::Code;
                }
            }
            Mode::Str(quote) => {
                if byte == b'\\' {
                    index += 1;
                } else if byte == quote {
                    mode = Mode::Code;
                    last_word = LastWord::Operand;
                    prev = Some(quote);
                }
            }
            Mode::Template => match byte {
                b'\\' => index += 1,
                b'`' => {
                    mode = Mode::Code;
                    last_word = LastWord::Operand;
                    prev = Some(b'`');
                }
                b'$' if bytes.get(index + 1) == Some(&b'{') => {
                    index += 1;
                    // The interpolation is a nesting level of its own for the
                    // recursive parser (nested templates parse recursively).
                    depth = depth.saturating_add(1);
                    interpolations.push(depth);
                    max_estimate = max_estimate.max(
                        depth
                            .saturating_add(ternary_open)
                            .saturating_add(unary_run)
                            .saturating_add(jsx_open),
                    );
                    mode = Mode::Code;
                    last_word = LastWord::None;
                    prev = Some(b'{');
                }
                _ => {}
            },
            Mode::Regex { in_class } => match byte {
                b'\\' => index += 1,
                b'[' if !in_class => mode = Mode::Regex { in_class: true },
                b']' => mode = Mode::Regex { in_class: false },
                b'\n' => {
                    // A regex cannot span lines: the heuristic misjudged a
                    // division, so fall back to code scanning.
                    mode = Mode::Code;
                    last_word = LastWord::Operand;
                    prev = Some(b'\n');
                }
                b'/' if !in_class => {
                    mode = Mode::Code;
                    last_word = LastWord::Operand;
                    prev = Some(b'/');
                }
                _ => {}
            },
            Mode::Code => {
                if byte.is_ascii_whitespace() {
                    index += 1;
                    continue;
                }
                if byte == b'/' && bytes.get(index + 1) == Some(&b'/') {
                    mode = Mode::LineComment;
                    index += 2;
                    continue;
                }
                if byte == b'/' && bytes.get(index + 1) == Some(&b'*') {
                    mode = Mode::BlockComment;
                    index += 2;
                    continue;
                }
                if is_word_byte(byte) {
                    let mut end = index;
                    while end < bytes.len() && is_word_byte(bytes[end]) {
                        end += 1;
                    }
                    let word = &source[index..end];
                    last_word = if byte.is_ascii_digit() {
                        LastWord::Operand
                    } else if prev != Some(b'.')
                        && matches!(word, "await" | "typeof" | "void" | "delete" | "new")
                    {
                        LastWord::PrefixOperator
                    } else if matches!(
                        word,
                        "return"
                            | "case"
                            | "throw"
                            | "in"
                            | "of"
                            | "instanceof"
                            | "do"
                            | "else"
                            | "yield"
                    ) {
                        LastWord::ExpressionKeyword
                    } else {
                        LastWord::Operand
                    };
                    if last_word == LastWord::PrefixOperator && expression_position(prev, last_word)
                    {
                        unary_run = unary_run.saturating_add(1);
                    } else {
                        unary_run = 0;
                    }
                    prev = bytes.get(end.wrapping_sub(1)).copied();
                    index = end;
                    max_estimate = max_estimate.max(
                        depth
                            .saturating_add(ternary_open)
                            .saturating_add(unary_run)
                            .saturating_add(jsx_open),
                    );
                    continue;
                }
                match byte {
                    b'\'' | b'"' => {
                        mode = Mode::Str(byte);
                        unary_run = 0;
                        last_word = LastWord::None;
                        prev = Some(byte);
                    }
                    b'`' => {
                        mode = Mode::Template;
                        unary_run = 0;
                        last_word = LastWord::None;
                        prev = Some(byte);
                    }
                    b'<' if jsx => {
                        let next = bytes.get(index + 1).copied();
                        if next == Some(b'/') {
                            // `</name>` / `</>`: consume the slash so it is
                            // not read as a regex start.
                            jsx_open = jsx_open.saturating_sub(1);
                            index += 1;
                        } else if expression_position(prev, last_word)
                            && next.is_some_and(|n| {
                                n.is_ascii_alphabetic() || matches!(n, b'>' | b'_' | b'$')
                            })
                        {
                            jsx_open = jsx_open.saturating_add(1);
                        } else {
                            angle_run = angle_run.saturating_add(1);
                        }
                        unary_run = 0;
                        last_word = LastWord::None;
                        prev = Some(byte);
                    }
                    b'<' => {
                        angle_run = angle_run.saturating_add(1);
                        unary_run = 0;
                        last_word = LastWord::None;
                        prev = Some(byte);
                    }
                    b'>' => {
                        if prev == Some(b'=') {
                            right_run = right_run.saturating_add(1);
                        } else {
                            angle_run = angle_run.saturating_sub(1);
                        }
                        unary_run = 0;
                        last_word = LastWord::None;
                        prev = Some(byte);
                    }
                    b';' | b',' => {
                        angle_run = 0;
                        right_run = 0;
                        unary_run = 0;
                        last_word = LastWord::None;
                        prev = Some(byte);
                    }
                    b'/' if jsx && bytes.get(index + 1) == Some(&b'>') => {
                        // Self-closing `/>`.
                        jsx_open = jsx_open.saturating_sub(1);
                        unary_run = 0;
                        last_word = LastWord::None;
                        prev = Some(byte);
                    }
                    b'/' if expression_position(prev, last_word) => {
                        mode = Mode::Regex { in_class: false };
                        last_word = LastWord::None;
                        // Regex contents are skipped; the literal becomes
                        // an operand when it closes.
                    }
                    b'/' => {
                        unary_run = 0;
                        last_word = LastWord::None;
                        prev = Some(byte);
                    }
                    b'(' | b'[' | b'{' => {
                        depth = depth.saturating_add(1);
                        if byte == b'{' {
                            angle_run = 0;
                            right_run = 0;
                        }
                        last_word = LastWord::None;
                        prev = Some(byte);
                    }
                    b')' | b']' => {
                        depth = depth.saturating_sub(1);
                        unary_run = 0;
                        last_word = LastWord::None;
                        prev = Some(byte);
                    }
                    b'}' => {
                        if interpolations.last() == Some(&depth) {
                            interpolations.pop();
                            depth = depth.saturating_sub(1);
                            mode = Mode::Template;
                            // The interpolation continues template text: this
                            // brace closes the level `${` opened.
                        } else {
                            depth = depth.saturating_sub(1);
                            angle_run = 0;
                            right_run = 0;
                            unary_run = 0;
                            prev = Some(byte);
                        }
                        last_word = LastWord::None;
                    }
                    b'?' => match bytes.get(index + 1) {
                        Some(b'.') | Some(b'?') | Some(b'=') => {
                            index += 1;
                            unary_run = 0;
                            last_word = LastWord::None;
                            prev = Some(b'?');
                        }
                        _ => {
                            ternary_open = ternary_open.saturating_add(1);
                            last_word = LastWord::None;
                            prev = Some(byte);
                        }
                    },
                    b':' => {
                        if ternary_open > 0 {
                            right_run = right_run.saturating_add(1);
                        }
                        ternary_open = ternary_open.saturating_sub(1);
                        unary_run = 0;
                        last_word = LastWord::None;
                        prev = Some(byte);
                    }
                    b'!' | b'~' => {
                        unary_run = unary_run.saturating_add(1);
                        last_word = LastWord::None;
                        prev = Some(byte);
                    }
                    b'+' | b'-' => {
                        if expression_position(prev, last_word) {
                            unary_run = unary_run.saturating_add(1);
                        } else {
                            unary_run = 0;
                        }
                        last_word = LastWord::None;
                        prev = Some(byte);
                    }
                    _ => {
                        unary_run = 0;
                        last_word = LastWord::None;
                        prev = Some(byte);
                    }
                }
                max_estimate = max_estimate.max(
                    depth
                        .saturating_add(ternary_open)
                        .saturating_add(unary_run)
                        .saturating_add(jsx_open)
                        .saturating_add(angle_run)
                        .saturating_add(right_run),
                );
            }
        }
        index += 1;
    }
    max_estimate
}

/// Whether the position after `prev`/`last_word` starts an expression: a `/`
/// there begins a regex literal and a `+`/`-`/prefix keyword there is a
/// unary operator.
fn expression_position(prev: Option<u8>, last_word: LastWord) -> bool {
    match last_word {
        LastWord::PrefixOperator | LastWord::ExpressionKeyword => return true,
        LastWord::Operand => return false,
        LastWord::None => {}
    }
    match prev {
        // Start of input is an expression position.
        None => true,
        // After an operand or a closer, a `/` divides and `+`/`-` are binary.
        Some(b')') | Some(b']') | Some(b'}') => false,
        Some(b'"') | Some(b'\'') | Some(b'`') => false,
        Some(b'/') => false,
        Some(byte) if byte.is_ascii_alphanumeric() || byte == b'_' || byte == b'$' => false,
        // Operators, openers, and punctuation are expression positions.
        Some(_) => true,
    }
}

#[cfg(test)]
mod parse_depth_tests;

/// #13908: a parse requested from inside a parse worker runs inline on it,
/// up to [`MAX_INLINE_PARSE_DEPTH`], with the same results and failure
/// mapping as a spawned worker.
#[cfg(test)]
mod inline_parse_tests;

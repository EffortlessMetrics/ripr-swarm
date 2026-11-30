//! CLI projection of producer-owned analysis progress onto stderr.
//!
//! This module does not invent stages, percentages, or analysis counters. It
//! renders [`crate::app::AnalysisProgressEvent`] records as bounded stderr
//! lines, throttles heartbeats, and restores the terminal on drop.

use crate::app::{
    AnalysisProgressEvent, AnalysisProgressScope, AnalysisProgressSink, AnalysisProgressStage,
};
use std::io::{self, Write};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, Weak};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

/// The `for_stderr` sink currently owning interactive stderr line discipline.
/// Shadowed `eprintln!` asks this owner to terminate a held-open TTY row
/// before printing, under the same mutex the heartbeat thread uses, so a
/// notice cannot glue onto the progress line or tear with a heartbeat.
static ACTIVE_STDERR_SINK: Mutex<Option<Weak<SinkInner>>> = Mutex::new(None);

/// Documented heartbeat and visibility policy for CLI progress.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) struct ProgressPolicy {
    /// Interactive terminals hold the first update until this duration so a
    /// sub-threshold run does not flash.
    pub min_visible: Duration,
    /// Non-TTY / CI streams (an agent's shell tool, a CI log) hold stage
    /// lines, and the success terminal, until the run has been active this
    /// long, so a run that finishes sooner prints nothing. A failed or
    /// cancelled terminal still projects, preceded by the held stage line.
    /// `RIPR_PROGRESS` zeroes it (immediate lines); long runs keep their
    /// liveness lines (#4957).
    pub non_tty_hold: Duration,
    /// First heartbeat is eligible only after the current stage has been
    /// active this long.
    pub first_heartbeat: Duration,
    /// Minimum spacing between heartbeats. This wall-time throttle is the
    /// only bound STANDARD places on a long-running stage, so liveness
    /// spans multi-minute walks while line growth stays one line per
    /// `heartbeat_every` of stage activity (#4957).
    pub heartbeat_every: Duration,
    /// Count ceiling for embedders that need one. STANDARD disables the
    /// count ceiling (`u32::MAX`) and relies on `heartbeat_every` alone:
    /// a fixed count stopped the heartbeat a third of the way into a
    /// minutes-long repo walk and left the rest of the run silent.
    pub max_heartbeats: u32,
}

impl ProgressPolicy {
    pub(crate) const STANDARD: Self = Self {
        min_visible: Duration::from_millis(250),
        non_tty_hold: Duration::from_secs(2),
        first_heartbeat: Duration::from_secs(2),
        heartbeat_every: Duration::from_secs(8),
        max_heartbeats: u32::MAX,
    };
}

/// Environment switch that silences the stderr progress stream the way
/// `--quiet` does (agent harnesses set it once instead of threading a flag
/// through every drill-in command).
pub(crate) const QUIET_ENV: &str = "RIPR_QUIET";

/// Prefix of every stderr progress line this sink formats. New commands must
/// go through [`format_stage_line`] / [`format_heartbeat_line`] (or this
/// constant) rather than restating the literal at the call site (#12103).
pub(crate) const PROGRESS_PREFIX: &str = "ripr progress: ";

/// Prefix of every `wrote <path>` narration line. The source-scan plus catalog
/// runtime guard in `quiet_narration_guard` / `cli_progress` fail when a new
/// command formats this literal outside the shared sink (#12103). #11955 owns
/// which lines count as narration.
pub(crate) const WROTE_PREFIX: &str = "ripr: wrote ";

/// Environment switch that keeps (forces) the stderr progress stream when a
/// machine format is selected and stderr is not a terminal, where progress is
/// otherwise off by default (#11598). `--quiet` and `RIPR_QUIET` still win.
pub(crate) const PROGRESS_ENV: &str = "RIPR_PROGRESS";

/// Environment switch semantics shared by `RIPR_QUIET` and `RIPR_PROGRESS`:
/// unset, empty, `0` or `false` (any case) are off; any other value is on.
/// Pure so the parse is testable without mutating the process environment.
fn env_switch_on(value: Option<&str>) -> bool {
    value.is_some_and(|raw| {
        let trimmed = raw.trim();
        !(trimmed.is_empty() || trimmed == "0" || trimmed.eq_ignore_ascii_case("false"))
    })
}

/// Environment twin of the global `-v`/`--verbose` flag: harnesses that
/// cannot edit argv (an editor server, an MCP host, a Git hook, CI) set it
/// once to get the same stderr diagnostics.
pub(crate) const VERBOSE_ENV: &str = "RIPR_VERBOSE";

/// `RIPR_VERBOSE` semantics, the same switch parse as `RIPR_QUIET`: unset,
/// empty, `0` or `false` (any case) leave verbose off; any other value turns
/// it on.
pub(crate) fn verbose_env_value(value: Option<&str>) -> bool {
    env_switch_on(value)
}

/// `RIPR_QUIET` semantics: unset, empty, `0` or `false` (any case) leave
/// progress on; any other value silences it.
pub(crate) fn quiet_env_value(value: Option<&str>) -> bool {
    env_switch_on(value)
}

/// The progress decision as a pure function of its inputs (#11598).
///
/// Silenced when `--quiet` or `RIPR_QUIET` asks for it. Otherwise a machine
/// format on a stderr that is not a terminal is silenced by default, so an
/// agent that merges or forwards stderr gets no `ripr progress:` noise;
/// `RIPR_PROGRESS` (any value but empty, `0` or `false`) restores the stream.
/// A terminal, or a human format, keeps progress.
pub(crate) fn progress_silenced_with(
    quiet_flag: bool,
    quiet_env: Option<&str>,
    progress_env: Option<&str>,
    machine_format: bool,
    stderr_is_terminal: bool,
) -> bool {
    if quiet_flag || quiet_env_value(quiet_env) {
        return true;
    }
    machine_format && !stderr_is_terminal && !env_switch_on(progress_env)
}

/// True when the stderr progress stream must not be wired: the command's
/// `--quiet` flag, the `RIPR_QUIET` environment switch, or a machine format
/// on a non-terminal stderr without `RIPR_PROGRESS`. Stdout, exit codes and
/// error text are unaffected.
pub(crate) fn progress_silenced(quiet_flag: bool, machine_format: bool) -> bool {
    use std::io::IsTerminal;
    progress_silenced_with(
        quiet_flag,
        std::env::var(QUIET_ENV).ok().as_deref(),
        std::env::var(PROGRESS_ENV).ok().as_deref(),
        machine_format,
        io::stderr().is_terminal(),
    )
}

/// `RIPR_PROGRESS` forces the stream, so on a non-terminal stderr it also
/// removes the quiet window and lines appear immediately. Pure for tests.
fn policy_with_progress_env(
    mut policy: ProgressPolicy,
    tty: bool,
    progress_env: Option<&str>,
) -> ProgressPolicy {
    if !tty && env_switch_on(progress_env) {
        policy.non_tty_hold = Duration::ZERO;
    }
    policy
}

/// Wake interval of the heartbeat thread between throttled ticks.
const HEARTBEAT_TICK: Duration = Duration::from_millis(50);

/// Elapsed classes used in heartbeat lines. Raw millisecond counts never
/// appear in the projection.
pub(crate) fn elapsed_class(elapsed: Duration) -> Option<&'static str> {
    const CLASSES: &[(u64, &str)] = &[
        (2_000, "2s"),
        (5_000, "5s"),
        (10_000, "10s"),
        (30_000, "30s"),
        (60_000, "1m"),
        (120_000, "2m"),
        (300_000, "5m"),
        (600_000, "10m"),
    ];
    let ms = elapsed.as_millis().min(u128::from(u64::MAX)) as u64;
    CLASSES
        .iter()
        .rev()
        .find(|(floor, _)| ms >= *floor)
        .map(|(_, label)| *label)
}

pub(crate) const fn stage_token(stage: AnalysisProgressStage) -> &'static str {
    stage.as_str()
}

pub(crate) const fn scope_token(scope: AnalysisProgressScope) -> &'static str {
    scope.as_str()
}

pub(crate) const fn stage_is_terminal(stage: AnalysisProgressStage) -> bool {
    matches!(
        stage,
        AnalysisProgressStage::Completed
            | AnalysisProgressStage::Cancelled
            | AnalysisProgressStage::Failed
    )
}

pub(crate) const fn stage_is_success_terminal(stage: AnalysisProgressStage) -> bool {
    matches!(stage, AnalysisProgressStage::Completed)
}

pub(crate) fn format_stage_line(
    stage: AnalysisProgressStage,
    scope: AnalysisProgressScope,
) -> String {
    format_stage_line_with_units(stage, scope, None, None)
}

pub(crate) fn format_stage_line_with_units(
    stage: AnalysisProgressStage,
    scope: AnalysisProgressScope,
    completed_units: Option<u64>,
    total_units: Option<u64>,
) -> String {
    let base = format!(
        "{PROGRESS_PREFIX}{} [{}]",
        stage_token(stage),
        scope_token(scope)
    );
    append_units_if_safe(base, completed_units, total_units)
}

pub(crate) fn format_heartbeat_line(stage: AnalysisProgressStage, class: &str) -> String {
    format_heartbeat_line_with_units(stage, class, None, None)
}

pub(crate) fn format_heartbeat_line_with_units(
    stage: AnalysisProgressStage,
    class: &str,
    completed_units: Option<u64>,
    total_units: Option<u64>,
) -> String {
    let base = format!(
        "{PROGRESS_PREFIX}{} still active after {class}",
        stage_token(stage)
    );
    // Insert the count before " still active" so the elapsed class stays last.
    match units_token(completed_units, total_units) {
        Some(token) => {
            let stage_name = stage_token(stage);
            let candidate =
                format!("{PROGRESS_PREFIX}{stage_name} {token} still active after {class}");
            if progress_line_is_safe(&candidate) {
                candidate
            } else {
                base
            }
        }
        None => base,
    }
}

fn units_token(completed_units: Option<u64>, total_units: Option<u64>) -> Option<String> {
    let (completed, total) = completed_units.zip(total_units)?;
    Some(format!("processed_{completed}_of_{total}"))
}

fn append_units_if_safe(
    base: String,
    completed_units: Option<u64>,
    total_units: Option<u64>,
) -> String {
    let Some(token) = units_token(completed_units, total_units) else {
        return base;
    };
    let candidate = format!("{base} {token}");
    if progress_line_is_safe(&candidate) {
        candidate
    } else {
        base
    }
}

/// TTY in-place overwrite: pad to the longest line shown so far so a shorter
/// successor cannot leave a stale suffix after CR.
pub(crate) fn tty_overwrite(line: &str, previous_width: usize) -> (String, usize) {
    let width = line.chars().count().max(previous_width);
    let mut rendered = String::from('\r');
    rendered.push_str(line);
    if let Some(pad) = width.checked_sub(line.chars().count()) {
        rendered.push_str(&" ".repeat(pad));
    }
    (rendered, width)
}

/// Fail closed: a projected line may only carry closed tokens and elapsed
/// classes. Absolute paths, percents, ETAs, and source text are rejected.
pub(crate) fn progress_line_is_safe(line: &str) -> bool {
    if line.starts_with(WROTE_PREFIX) {
        return false;
    }
    if !line.starts_with(PROGRESS_PREFIX) {
        return false;
    }
    if line.len() > 80 {
        return false;
    }
    if line.contains('/') || line.contains('\\') {
        return false;
    }
    let lowered = line.to_ascii_lowercase();
    if lowered.contains('%') || lowered.contains("eta") {
        return false;
    }
    let payload = &line[PROGRESS_PREFIX.len()..];
    payload.chars().all(|ch| {
        ch.is_ascii_lowercase() || ch.is_ascii_digit() || matches!(ch, '_' | ' ' | '[' | ']' | ':')
    })
}

/// Wall-clock source for the projection. Production passes [`Instant::now`];
/// tests inject a fake clock so multi-minute heartbeat cadence can be
/// discriminated without real sleeps.
type NowFn = Arc<dyn Fn() -> Instant + Send + Sync>;

struct Projection {
    writer: Box<dyn Write + Send>,
    tty: bool,
    policy: ProgressPolicy,
    current_stage: Option<AnalysisProgressStage>,
    current_scope: Option<AnalysisProgressScope>,
    /// Last non-terminal stage seen, kept for a held failure's context line.
    last_active_stage: Option<AnalysisProgressStage>,
    terminal: bool,
    visible: bool,
    started: Instant,
    stage_started: Instant,
    last_heartbeat: Option<Instant>,
    heartbeat_count: u32,
    in_place: bool,
    tty_width: usize,
    /// Quiet window before the first line: `min_visible` on a terminal,
    /// `non_tty_hold` otherwise. Zero means lines are visible at once.
    hold: Duration,
    hold_success: bool,
    user_fixable_failure: bool,
    pending_success: Option<AnalysisProgressEvent>,
    completed_units: Option<u64>,
    total_units: Option<u64>,
    now: NowFn,
}

struct SinkInner {
    state: Mutex<Projection>,
    stop: Arc<AtomicBool>,
    heartbeat: Mutex<Option<JoinHandle<()>>>,
    /// Set by the heartbeat thread just before it waits out a tick, so the
    /// shutdown-timing test measures only joins of a thread already waiting.
    #[cfg(test)]
    heartbeat_waiting: AtomicBool,
}

pub(crate) struct CliProgressSink {
    inner: Arc<SinkInner>,
}

/// Build the writer behind [`CliProgressSink::for_stderr`]. Production keeps
/// the raw `io::stderr()` handle: a closed stderr stays a discarded write
/// result, not a `print!` panic. In a test build libtest intercepts only the
/// macro output route, so the raw handle pushed progress lines past capture
/// onto the real stderr. In the nightly Windows advisory's streamed log, where
/// cargo merges harness stdout and stderr, such a line landed inside a
/// concurrent harness row and the fail-closed summarizer refused the whole run
/// (nightly 42342172389, run 2: `test cli::commands::check::gap_ledger_legend_
/// tests::legend_marker_lives_under_the_workspace_output_tree_and_is_written_
/// once ... ripr progress: loading_input [diff]`, 18015 announced vs 18014
/// observed rows; #9272). Test builds publish through `std::eprint!` instead,
/// which libtest captures per test. Pinned by
/// `stderr_progress_is_captured_in_test_builds`, the stderr twin of #13303's
/// stdout discriminator.
fn capture_aware_stderr_writer() -> Box<dyn Write + Send> {
    #[cfg(test)]
    {
        Box::new(CaptureAwareStderr)
    }
    #[cfg(not(test))]
    {
        Box::new(io::stderr())
    }
}

/// Test-build `Write` front that publishes through the capture-aware
/// `std::eprint!` route. It must not call back into the stderr notice owner:
/// the sink already holds its projection mutex while writing.
#[cfg(test)]
struct CaptureAwareStderr;

// A test can freeze the next stderr sink's elapsed time without changing its
// caller-selected policy. The closure carries that instant into workers.
#[cfg(test)]
thread_local! {
    static FROZEN_STDERR_CLOCK: std::cell::Cell<Option<Instant>> = const {
        std::cell::Cell::new(None)
    };
}

#[cfg(test)]
impl Write for CaptureAwareStderr {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        std::eprint!("{}", String::from_utf8_lossy(buf));
        Ok(buf.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

impl CliProgressSink {
    pub(crate) fn for_stderr(tty: bool, policy: ProgressPolicy) -> Self {
        let policy =
            policy_with_progress_env(policy, tty, std::env::var(PROGRESS_ENV).ok().as_deref());
        let writer = capture_aware_stderr_writer();
        #[cfg(not(test))]
        let sink = Self::with_writer(writer, tty, policy);
        #[cfg(test)]
        let sink = match FROZEN_STDERR_CLOCK.take() {
            Some(instant) => {
                assert!(
                    !tty,
                    "a piped command must select the non-TTY progress sink"
                );
                Self::with_writer_and_clock(writer, tty, policy, Arc::new(move || instant))
            }
            None => Self::with_writer(writer, tty, policy),
        };
        sink.hold_success_terminal();
        sink.install_as_stderr_notice_owner();
        sink
    }

    /// Mid-run stderr notice: finish any held-open TTY progress row, then
    /// write the notice as its own newline-delimited line on the same
    /// writer the heartbeat uses. The next progress update resumes in-place
    /// on the following row.
    #[cfg_attr(
        not(test),
        expect(
            dead_code,
            reason = "production notices enter through try_emit_notice; tests drive this owner method on a shared buffer"
        )
    )]
    pub(crate) fn notice(&self, message: &str) {
        Self::write_notice(&mut Self::lock_state(&self.inner), message);
    }

    fn install_as_stderr_notice_owner(&self) {
        *lock_active_stderr_sink() = Some(Arc::downgrade(&self.inner));
    }

    fn uninstall_as_stderr_notice_owner(&self) {
        let mut slot = lock_active_stderr_sink();
        if let Some(current) = slot.as_ref().and_then(Weak::upgrade)
            && Arc::ptr_eq(&current, &self.inner)
        {
            *slot = None;
        }
    }

    /// CLI command success is later than producer `completed`. Hold that
    /// terminal until [`Self::commit_success`] so a later artifact/stdout
    /// failure can still project `failed`.
    pub(crate) fn hold_success_terminal(&self) {
        Self::lock_state(&self.inner).hold_success = true;
    }

    pub(crate) fn commit_success(&self) {
        let mut projection = Self::lock_state(&self.inner);
        let Some(event) = projection.pending_success.take() else {
            return;
        };
        Self::project_terminal(&mut projection, event);
    }

    pub(crate) fn with_writer(
        writer: Box<dyn Write + Send>,
        tty: bool,
        policy: ProgressPolicy,
    ) -> Self {
        Self::with_writer_and_clock(writer, tty, policy, Arc::new(Instant::now))
    }

    fn with_writer_and_clock(
        writer: Box<dyn Write + Send>,
        tty: bool,
        policy: ProgressPolicy,
        now: NowFn,
    ) -> Self {
        let started = now();
        let hold = if tty {
            policy.min_visible
        } else {
            policy.non_tty_hold
        };
        Self {
            inner: Arc::new(SinkInner {
                state: Mutex::new(Projection {
                    writer,
                    tty,
                    policy,
                    current_stage: None,
                    current_scope: None,
                    last_active_stage: None,
                    terminal: false,
                    visible: hold.is_zero(),
                    started,
                    stage_started: started,
                    last_heartbeat: None,
                    heartbeat_count: 0,
                    in_place: false,
                    tty_width: 0,
                    hold,
                    hold_success: false,
                    user_fixable_failure: false,
                    pending_success: None,
                    completed_units: None,
                    total_units: None,
                    now,
                }),
                stop: Arc::new(AtomicBool::new(false)),
                heartbeat: Mutex::new(None),
                #[cfg(test)]
                heartbeat_waiting: AtomicBool::new(false),
            }),
        }
    }

    fn lock_state(inner: &SinkInner) -> std::sync::MutexGuard<'_, Projection> {
        match inner.state.lock() {
            Ok(guard) => guard,
            Err(poisoned) => poisoned.into_inner(),
        }
    }

    fn write_line(projection: &mut Projection, line: &str) {
        if !progress_line_is_safe(line) {
            return;
        }
        let rendered = if projection.tty {
            projection.in_place = true;
            let (owned, width) = tty_overwrite(line, projection.tty_width);
            projection.tty_width = width;
            owned
        } else {
            let mut owned = line.to_string();
            owned.push('\n');
            owned
        };
        let _ = projection.writer.write_all(rendered.as_bytes());
        let _ = projection.writer.flush();
    }

    fn finish_in_place(projection: &mut Projection) {
        if projection.in_place {
            let _ = projection.writer.write_all(b"\n");
            let _ = projection.writer.flush();
            projection.in_place = false;
            // The closed row no longer participates in overwrite padding.
            // A later in-place resume starts width tracking on the new line.
            projection.tty_width = 0;
        }
    }

    fn write_notice(projection: &mut Projection, message: &str) {
        Self::finish_in_place(projection);
        let mut owned = crate::terminal_text::terminal_safe(message.to_string());
        owned.push('\n');
        let _ = projection.writer.write_all(owned.as_bytes());
        let _ = projection.writer.flush();
    }

    fn emit_event(&self, event: AnalysisProgressEvent) {
        Self::emit_event_inner(&self.inner, event);
    }

    fn emit_event_inner(inner: &Arc<SinkInner>, event: AnalysisProgressEvent) {
        let mut projection = Self::lock_state(inner);
        if projection.terminal {
            return;
        }
        let now = (projection.now)();
        if projection.current_stage.is_none() {
            projection.started = now;
        }
        if projection.current_stage != Some(event.stage) {
            projection.stage_started = now;
            projection.last_heartbeat = None;
            projection.completed_units = None;
            projection.total_units = None;
        }
        if let (Some(completed), Some(total)) = (event.completed_units, event.total_units) {
            projection.total_units = Some(total);
            projection.completed_units = Some(
                projection
                    .completed_units
                    .map(|prev| prev.max(completed))
                    .unwrap_or(completed),
            );
        }
        if !stage_is_terminal(event.stage) {
            projection.last_active_stage = Some(event.stage);
        }
        projection.current_stage = Some(event.stage);
        projection.current_scope = Some(event.scope);

        if event.stage == AnalysisProgressStage::Failed && projection.user_fixable_failure {
            // #9922: the caller prints the real, user-fixable error; a
            // `failed` line beside it reads like an internal crash.
            projection.terminal = true;
            Self::finish_in_place(&mut projection);
            return;
        }
        if stage_is_terminal(event.stage) {
            if projection.hold_success && stage_is_success_terminal(event.stage) {
                projection.pending_success = Some(event);
                return;
            }
            Self::project_terminal(&mut projection, event);
            return;
        }

        if !projection.visible && now.duration_since(projection.started) < projection.hold {
            return;
        }
        projection.visible = true;
        let line = format_stage_line_with_units(
            event.stage,
            event.scope,
            projection.completed_units,
            projection.total_units,
        );
        Self::write_line(&mut projection, &line);
    }

    fn project_terminal(projection: &mut Projection, event: AnalysisProgressEvent) {
        projection.terminal = true;
        let too_short = !projection.visible
            && stage_is_success_terminal(event.stage)
            && (projection.now)().duration_since(projection.started) < projection.hold;
        if too_short {
            Self::finish_in_place(projection);
            return;
        }
        if !projection.visible
            && !projection.tty
            && let Some(stage) = projection.last_active_stage
        {
            // A held run keeps its context: the stage in flight precedes the
            // terminal line. That covers a failure or cancel inside the hold,
            // and a success that crossed the hold between heartbeat ticks.
            let line = format_stage_line_with_units(
                stage,
                event.scope,
                projection.completed_units,
                projection.total_units,
            );
            Self::write_line(projection, &line);
        }
        projection.visible = true;
        let line = format_stage_line(event.stage, event.scope);
        Self::write_line(projection, &line);
        Self::finish_in_place(projection);
    }

    fn project_held_failure(projection: &mut Projection) {
        let Some(event) = projection.pending_success.take() else {
            return;
        };
        if projection.user_fixable_failure {
            // #9922: the held analysis succeeded and the command then refused
            // a user-fixable input (a `context` selector miss); the caller
            // prints the real error, so no `failed` line beside it.
            projection.terminal = true;
            Self::finish_in_place(projection);
            return;
        }
        Self::project_terminal(
            projection,
            AnalysisProgressEvent {
                stage: AnalysisProgressStage::Failed,
                scope: event.scope,
                completed_units: None,
                total_units: None,
                elapsed_ms: event.elapsed_ms,
            },
        );
    }

    fn heartbeat_tick(inner: &SinkInner) {
        let mut projection = Self::lock_state(inner);
        if projection.terminal || projection.pending_success.is_some() {
            return;
        }
        if projection.heartbeat_count >= projection.policy.max_heartbeats {
            return;
        }
        let Some(stage) = projection.current_stage else {
            return;
        };
        if stage_is_terminal(stage) {
            return;
        }
        let now = (projection.now)();
        if !projection.visible {
            if now.duration_since(projection.started) < projection.hold {
                return;
            }
            let Some(scope) = projection.current_scope else {
                return;
            };
            projection.visible = true;
            let line = format_stage_line_with_units(
                stage,
                scope,
                projection.completed_units,
                projection.total_units,
            );
            Self::write_line(&mut projection, &line);
            if !projection.tty {
                // The stage line just disclosed the run; the first
                // heartbeat waits a full interval instead of doubling it.
                projection.last_heartbeat = Some(now);
                return;
            }
        }
        let stage_age = now.duration_since(projection.stage_started);
        if stage_age < projection.policy.first_heartbeat {
            return;
        }
        if let Some(last) = projection.last_heartbeat
            && now.duration_since(last) < projection.policy.heartbeat_every
        {
            return;
        }
        let Some(class) = elapsed_class(stage_age) else {
            return;
        };
        let line = if projection.completed_units.is_none() && projection.total_units.is_none() {
            format_heartbeat_line(stage, class)
        } else {
            format_heartbeat_line_with_units(
                stage,
                class,
                projection.completed_units,
                projection.total_units,
            )
        };
        Self::write_line(&mut projection, &line);
        projection.last_heartbeat = Some(now);
        projection.heartbeat_count = projection.heartbeat_count.saturating_add(1);
    }

    fn start_heartbeat_thread(&self) {
        Self::start_heartbeat_thread_inner(&self.inner);
    }

    fn start_heartbeat_thread_inner(inner: &Arc<SinkInner>) {
        let mut slot = match inner.heartbeat.lock() {
            Ok(guard) => guard,
            Err(poisoned) => poisoned.into_inner(),
        };
        if slot.is_some() || inner.stop.load(Ordering::Relaxed) {
            return;
        }
        let inner = Arc::clone(inner);
        *slot = Some(thread::spawn(move || {
            while !inner.stop.load(Ordering::Relaxed) {
                // Parked rather than slept: `stop_heartbeat` unparks the
                // thread so a terminal stage joins it at once instead of
                // waiting out the tick (#5348). A spurious or early wakeup
                // only runs one more throttled tick.
                #[cfg(test)]
                inner.heartbeat_waiting.store(true, Ordering::Release);
                thread::park_timeout(HEARTBEAT_TICK);
                if inner.stop.load(Ordering::Relaxed) {
                    break;
                }
                CliProgressSink::heartbeat_tick(&inner);
            }
        }));
    }

    fn stop_heartbeat(&self) {
        self.inner.stop.store(true, Ordering::Relaxed);
        let mut slot = match self.inner.heartbeat.lock() {
            Ok(guard) => guard,
            Err(poisoned) => poisoned.into_inner(),
        };
        if let Some(handle) = slot.take() {
            handle.thread().unpark();
            let _ = handle.join();
        }
    }
}

impl AnalysisProgressSink for CliProgressSink {
    fn user_fixable_failure(&self) {
        Self::lock_state(&self.inner).user_fixable_failure = true;
    }

    fn emit(&self, event: AnalysisProgressEvent) {
        self.emit_event(event);
        if stage_is_terminal(event.stage) || Self::lock_state(&self.inner).terminal {
            self.stop_heartbeat();
        } else {
            self.start_heartbeat_thread();
        }
    }

    fn unit_emitter(&self) -> Option<Arc<dyn Fn(u64, u64) + Send + Sync>> {
        let inner = Arc::clone(&self.inner);
        Some(Arc::new(move |completed, total| {
            let (scope, elapsed_ms) = {
                let projection = CliProgressSink::lock_state(&inner);
                let scope = projection
                    .current_scope
                    .unwrap_or(AnalysisProgressScope::Repo);
                let now = (projection.now)();
                let elapsed_ms = u64::try_from(now.duration_since(projection.started).as_millis())
                    .unwrap_or(u64::MAX);
                (scope, elapsed_ms)
            };
            CliProgressSink::emit_event_inner(
                &inner,
                AnalysisProgressEvent {
                    stage: AnalysisProgressStage::Analyzing,
                    scope,
                    completed_units: Some(completed),
                    total_units: Some(total),
                    elapsed_ms,
                },
            );
            if !CliProgressSink::lock_state(&inner).terminal {
                CliProgressSink::start_heartbeat_thread_inner(&inner);
            }
        }))
    }
}

impl CliProgressSink {
    /// Close the progress run of an analysis the caller has given up on
    /// (the `check` wall-clock budget, #5369) while its worker may still be
    /// running and holding this sink. Projects a `cancelled` terminal for the
    /// stage in flight, ends the heartbeat and the in-place row, and ignores
    /// later events, so the refusal text that follows does not interleave
    /// with progress output.
    pub(crate) fn abandon(&self) {
        self.abandon_or_close(None);
    }

    /// [`Self::abandon`] for a caller that owns the run's scope even before
    /// the worker reports a stage (`pilot`'s deadline, #5444): the run always
    /// ends with exactly one `cancelled` line at that scope, whether or not
    /// the worker reached its first stage or its own cancellation checkpoint
    /// before the process exits.
    pub(crate) fn abandon_with_scope(&self, scope: AnalysisProgressScope) {
        self.abandon_or_close(Some(scope));
    }

    fn abandon_or_close(&self, fallback: Option<AnalysisProgressScope>) {
        self.stop_heartbeat();
        {
            let mut projection = Self::lock_state(&self.inner);
            if !projection.terminal
                && let Some(scope) = projection.current_scope.or(fallback)
            {
                Self::project_terminal(
                    &mut projection,
                    AnalysisProgressEvent {
                        stage: AnalysisProgressStage::Cancelled,
                        scope,
                        completed_units: None,
                        total_units: None,
                        elapsed_ms: 0,
                    },
                );
            }
            projection.pending_success = None;
            projection.terminal = true;
            Self::finish_in_place(&mut projection);
        }
        self.uninstall_as_stderr_notice_owner();
    }
}

impl Drop for CliProgressSink {
    fn drop(&mut self) {
        self.stop_heartbeat();
        {
            let mut projection = Self::lock_state(&self.inner);
            Self::project_held_failure(&mut projection);
            Self::finish_in_place(&mut projection);
        }
        // Uninstall after the in-place row is closed so a concurrent
        // `eprintln!` still serializes through this owner until Drop is done.
        self.uninstall_as_stderr_notice_owner();
    }
}

fn lock_active_stderr_sink() -> std::sync::MutexGuard<'static, Option<Weak<SinkInner>>> {
    match ACTIVE_STDERR_SINK.lock() {
        Ok(guard) => guard,
        Err(poisoned) => poisoned.into_inner(),
    }
}

/// Route a shadowed `eprintln!` through the active `for_stderr` sink when
/// one exists. Returns `false` when the caller should use `std::eprintln!`.
pub(crate) fn try_emit_notice(message: &str) -> bool {
    // Upgrade under the registry lock, then release it before taking the
    // projection mutex. Holding both is a deadlock against Drop, which
    // finishes the in-place row under the projection mutex and then
    // uninstalls the registry entry.
    let inner = {
        let slot = lock_active_stderr_sink();
        slot.as_ref().and_then(Weak::upgrade)
    };
    let Some(inner) = inner else {
        return false;
    };
    CliProgressSink::write_notice(&mut CliProgressSink::lock_state(&inner), message);
    true
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Mutex as StdMutex;

    /// #12103: the production sink formats `ripr progress:` only through
    /// [`PROGRESS_PREFIX`]. A restated literal in `format_stage_line` or
    /// `format_heartbeat_line` would bypass that constant.
    #[test]
    fn progress_prefix_is_the_only_formatted_progress_literal_in_this_sink() {
        let production = production_source(include_str!("progress.rs"));
        let hits = production.match_indices("\"ripr progress:").count();
        assert_eq!(
            hits, 1,
            "PROGRESS_PREFIX must be the only production `ripr progress:` string literal"
        );
        assert!(
            production.contains("pub(crate) const PROGRESS_PREFIX"),
            "the remaining literal must be the PROGRESS_PREFIX definition"
        );
        assert!(
            production.contains("{PROGRESS_PREFIX}"),
            "stage/heartbeat formatters must interpolate PROGRESS_PREFIX"
        );
        assert!(
            format_stage_line(
                AnalysisProgressStage::Analyzing,
                AnalysisProgressScope::Diff
            )
            .starts_with(PROGRESS_PREFIX),
            "stage lines must start with PROGRESS_PREFIX"
        );
        assert!(
            format_heartbeat_line(AnalysisProgressStage::Analyzing, "2s")
                .starts_with(PROGRESS_PREFIX),
            "heartbeat lines must start with PROGRESS_PREFIX"
        );
        let wrote_hits = production.match_indices("\"ripr: wrote ").count();
        assert_eq!(
            wrote_hits, 1,
            "WROTE_PREFIX must be the only production `ripr: wrote ` string literal"
        );
        assert!(
            !progress_line_is_safe(&format!("{WROTE_PREFIX}target/ripr/example.json")),
            "wrote narration carries paths and must not pass the progress-line safety gate"
        );
    }

    fn production_source(src: &str) -> String {
        match src.find("#[cfg(test)]") {
            Some(index) => src[..index].to_string(),
            None => src.to_string(),
        }
    }

    /// #11580: `RIPR_QUIET` silences progress for any value but the explicit
    /// off spellings; unset keeps it.
    #[test]
    fn quiet_env_value_silences_on_any_value_but_the_off_spellings() {
        for on in ["1", "true", "yes", "on", " 1 ", "anything"] {
            assert!(quiet_env_value(Some(on)), "{on:?} must silence progress");
        }
        for off in ["", "  ", "0", " 0 ", "false", "FALSE", "False"] {
            assert!(!quiet_env_value(Some(off)), "{off:?} must keep progress");
        }
        assert!(!quiet_env_value(None), "unset keeps progress");
    }

    /// `RIPR_VERBOSE` turns verbose on for any value but the off spellings.
    #[test]
    fn verbose_env_value_enables_on_any_value_but_the_off_spellings() {
        for on in ["1", "true", "yes", " 1 ", "anything"] {
            assert!(verbose_env_value(Some(on)), "{on:?} must enable verbose");
        }
        for off in ["", "  ", "0", "false", "FALSE"] {
            assert!(
                !verbose_env_value(Some(off)),
                "{off:?} must leave verbose off"
            );
        }
        assert!(!verbose_env_value(None), "unset leaves verbose off");
        assert_eq!(VERBOSE_ENV, "RIPR_VERBOSE");
    }

    /// #11598: the full decision table. Machine format plus a non-terminal
    /// stderr is silent by default; a terminal, a human format, or
    /// `RIPR_PROGRESS` keeps progress; `--quiet` / `RIPR_QUIET` always win.
    #[test]
    fn progress_default_is_off_only_for_machine_formats_on_a_non_terminal() {
        struct Case {
            quiet: bool,
            quiet_env: Option<&'static str>,
            progress_env: Option<&'static str>,
            machine: bool,
            terminal: bool,
            silenced: bool,
        }
        let case = |quiet, quiet_env, progress_env, machine, terminal, silenced| Case {
            quiet,
            quiet_env,
            progress_env,
            machine,
            terminal,
            silenced,
        };
        let table = [
            case(false, None, None, true, false, true),
            case(false, None, None, true, true, false),
            case(false, None, None, false, false, false),
            case(false, None, None, false, true, false),
            case(false, None, Some("1"), true, false, false),
            case(false, None, Some("always"), true, false, false),
            case(false, None, Some("0"), true, false, true),
            case(true, None, Some("1"), true, false, true),
            case(false, Some("1"), Some("1"), true, false, true),
            case(true, None, None, false, true, true),
            case(false, Some("0"), None, false, false, false),
        ];
        for row in table {
            assert_eq!(
                progress_silenced_with(
                    row.quiet,
                    row.quiet_env,
                    row.progress_env,
                    row.machine,
                    row.terminal
                ),
                row.silenced,
                "quiet={} RIPR_QUIET={:?} RIPR_PROGRESS={:?} machine={} terminal={}",
                row.quiet,
                row.quiet_env,
                row.progress_env,
                row.machine,
                row.terminal
            );
        }
    }
    use std::sync::atomic::AtomicU64;

    /// Milliseconds of fake time elapsed since construction. The produced
    /// `NowFn` lets a test drive `heartbeat_tick` through minutes of stage
    /// activity deterministically.
    #[derive(Clone)]
    struct FakeClock(Arc<AtomicU64>);

    impl FakeClock {
        fn start() -> (Self, NowFn) {
            let offset = Arc::new(AtomicU64::new(0));
            let base = Instant::now();
            let driven = Arc::clone(&offset);
            let now: NowFn =
                Arc::new(move || base + Duration::from_millis(driven.load(Ordering::Relaxed)));
            (Self(offset), now)
        }

        fn advance_millis(&self, millis: u64) {
            self.0.fetch_add(millis, Ordering::Relaxed);
        }

        fn millis(&self) -> u64 {
            self.0.load(Ordering::Relaxed)
        }
    }

    #[derive(Clone)]
    struct Buffer(Arc<StdMutex<Vec<u8>>>);

    impl Buffer {
        fn new() -> Self {
            Self(Arc::new(StdMutex::new(Vec::new())))
        }

        fn text(&self) -> String {
            let bytes = match self.0.lock() {
                Ok(guard) => guard.clone(),
                Err(poisoned) => poisoned.into_inner().clone(),
            };
            String::from_utf8_lossy(&bytes).into_owned()
        }
    }

    impl Write for Buffer {
        fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
            match self.0.lock() {
                Ok(mut guard) => guard.extend_from_slice(buf),
                Err(poisoned) => poisoned.into_inner().extend_from_slice(buf),
            };
            Ok(buf.len())
        }

        fn flush(&mut self) -> io::Result<()> {
            Ok(())
        }
    }

    struct BrokenWriter;

    impl Write for BrokenWriter {
        fn write(&mut self, _: &[u8]) -> io::Result<usize> {
            Err(io::Error::other("progress sink failed"))
        }

        fn flush(&mut self) -> io::Result<()> {
            Ok(())
        }
    }

    fn tty_visible_line(text: &str) -> String {
        let body = text.strip_suffix('\n').unwrap_or(text);
        let last = body.rsplit('\n').next().unwrap_or("");
        let mut line = Vec::<u8>::new();
        let mut col = 0usize;
        for byte in last.bytes() {
            match byte {
                b'\r' => col = 0,
                other => {
                    if col < line.len() {
                        line[col] = other;
                    } else {
                        line.push(other);
                    }
                    col = col.saturating_add(1);
                }
            }
        }
        String::from_utf8_lossy(&line).trim_end().to_owned()
    }

    fn event(stage: AnalysisProgressStage) -> AnalysisProgressEvent {
        AnalysisProgressEvent {
            stage,
            scope: AnalysisProgressScope::Diff,
            completed_units: None,
            total_units: None,
            elapsed_ms: 0,
        }
    }

    fn non_tty_policy() -> ProgressPolicy {
        ProgressPolicy {
            min_visible: Duration::ZERO,
            non_tty_hold: Duration::ZERO,
            first_heartbeat: Duration::from_secs(2),
            heartbeat_every: Duration::from_millis(50),
            max_heartbeats: 4,
        }
    }

    #[test]
    fn non_tty_stage_lines_are_newline_delimited_and_path_free() {
        let buffer = Buffer::new();
        let sink = CliProgressSink::with_writer(Box::new(buffer.clone()), false, non_tty_policy());
        sink.emit(event(AnalysisProgressStage::LoadingInput));
        sink.emit(event(AnalysisProgressStage::Analyzing));
        sink.emit(event(AnalysisProgressStage::BuildingOutput));
        sink.emit(event(AnalysisProgressStage::Completed));
        let text = buffer.text();
        assert!(!text.contains('\u{1b}'));
        assert!(!text.contains('\r'));
        assert!(!text.contains('%'));
        assert!(!text.to_ascii_lowercase().contains("eta"));
        assert!(text.contains("ripr progress: loading_input [diff]"));
        assert!(text.contains("ripr progress: analyzing [diff]"));
        assert!(text.contains("ripr progress: building_output [diff]"));
        assert!(text.contains("ripr progress: completed [diff]"));
        assert_eq!(text.matches("ripr progress: completed").count(), 1);
        for line in text.lines() {
            assert!(progress_line_is_safe(line), "unsafe progress line: {line}");
        }
    }

    #[test]
    fn unknown_totals_never_render_as_percentage_or_eta() {
        let buffer = Buffer::new();
        let sink = CliProgressSink::with_writer(Box::new(buffer.clone()), false, non_tty_policy());
        sink.emit(AnalysisProgressEvent {
            stage: AnalysisProgressStage::Analyzing,
            scope: AnalysisProgressScope::Diff,
            completed_units: Some(3),
            total_units: None,
            elapsed_ms: 4_000,
        });
        let text = buffer.text();
        assert!(!text.contains('%'));
        assert!(!text.contains("3/"));
        assert!(!text.contains("processed_3"));
        assert!(!text.to_ascii_lowercase().contains("eta"));
        assert!(text.contains("analyzing [diff]"));
    }

    #[test]
    fn known_seam_totals_render_processed_n_of_total_without_slash_or_percent() {
        let buffer = Buffer::new();
        let sink = CliProgressSink::with_writer(Box::new(buffer.clone()), false, non_tty_policy());
        sink.emit(AnalysisProgressEvent {
            stage: AnalysisProgressStage::Analyzing,
            scope: AnalysisProgressScope::Repo,
            completed_units: Some(500),
            total_units: Some(10_000),
            elapsed_ms: 4_000,
        });
        let text = buffer.text();
        assert!(
            text.contains("ripr progress: analyzing [repo] processed_500_of_10000"),
            "honest units must appear on the default stderr stream: {text}"
        );
        assert!(!text.contains('%'));
        assert!(!text.contains("500/"));
        assert!(!text.to_ascii_lowercase().contains("eta"));
        for line in text.lines() {
            assert!(progress_line_is_safe(line), "unsafe progress line: {line}");
        }
    }

    #[test]
    fn unit_emitter_does_not_leak_inner_arc() {
        let buffer = Buffer::new();
        let sink = CliProgressSink::with_writer(Box::new(buffer), false, non_tty_policy());
        let before = Arc::strong_count(&sink.inner);
        assert!(sink.unit_emitter().is_some());
        if let Some(emitter) = sink.unit_emitter() {
            emitter(1, 10);
            let after_first = Arc::strong_count(&sink.inner);
            emitter(2, 10);
            assert_eq!(
                Arc::strong_count(&sink.inner),
                after_first,
                "each unit update must not retain another inner Arc clone"
            );
            drop(emitter);
            sink.stop_heartbeat();
            assert_eq!(
                Arc::strong_count(&sink.inner),
                before,
                "dropped emitter and heartbeat must release borrowed inner handles"
            );
        }
    }

    #[test]
    fn out_of_order_unit_reports_keep_monotonic_display_count() {
        let buffer = Buffer::new();
        let sink = CliProgressSink::with_writer(Box::new(buffer.clone()), false, non_tty_policy());
        sink.emit(AnalysisProgressEvent {
            stage: AnalysisProgressStage::Analyzing,
            scope: AnalysisProgressScope::Repo,
            completed_units: Some(1_000),
            total_units: Some(10_000),
            elapsed_ms: 0,
        });
        sink.emit(AnalysisProgressEvent {
            stage: AnalysisProgressStage::Analyzing,
            scope: AnalysisProgressScope::Repo,
            completed_units: Some(500),
            total_units: Some(10_000),
            elapsed_ms: 0,
        });
        let text = buffer.text();
        assert!(
            text.contains("processed_1000_of_10000"),
            "displayed count must not regress on delayed worker reports: {text}"
        );
        assert!(
            !text.contains("processed_500_of_10000"),
            "stale lower counts must not overwrite the row: {text}"
        );
    }

    #[test]
    fn heartbeat_repeats_last_honest_units_without_slash() {
        let buffer = Buffer::new();
        let (clock, now) = FakeClock::start();
        let sink = CliProgressSink::with_writer_and_clock(
            Box::new(buffer.clone()),
            false,
            non_tty_policy(),
            now,
        );
        sink.emit(AnalysisProgressEvent {
            stage: AnalysisProgressStage::Analyzing,
            scope: AnalysisProgressScope::Repo,
            completed_units: Some(500),
            total_units: Some(10_000),
            elapsed_ms: 0,
        });
        sink.stop_heartbeat();
        clock.advance_millis(2_000);
        CliProgressSink::heartbeat_tick(&sink.inner);
        let text = buffer.text();
        assert!(
            text.contains("processed_500_of_10000 still active after 2s"),
            "heartbeats must keep the last honest count: {text}"
        );
        assert!(!text.contains("500/"));
        assert!(!text.contains('%'));
        for line in text.lines() {
            assert!(progress_line_is_safe(line), "unsafe progress line: {line}");
        }
    }

    #[test]
    fn oversized_unit_token_is_omitted_rather_than_rendered_unsafe() {
        let line = format_stage_line_with_units(
            AnalysisProgressStage::Analyzing,
            AnalysisProgressScope::Repo,
            Some(u64::MAX),
            Some(u64::MAX),
        );
        assert_eq!(line, "ripr progress: analyzing [repo]");
        assert!(progress_line_is_safe(&line));
    }

    #[test]
    fn tty_short_run_does_not_flash_completed() {
        let buffer = Buffer::new();
        let policy = ProgressPolicy {
            min_visible: Duration::from_secs(30),
            non_tty_hold: Duration::ZERO,
            first_heartbeat: Duration::from_secs(30),
            heartbeat_every: Duration::from_secs(30),
            max_heartbeats: 1,
        };
        let sink = CliProgressSink::with_writer(Box::new(buffer.clone()), true, policy);
        sink.emit(event(AnalysisProgressStage::LoadingInput));
        sink.emit(event(AnalysisProgressStage::Completed));
        drop(sink);
        assert!(
            !buffer.text().contains("ripr progress:"),
            "sub-threshold TTY run must not spray stages: {}",
            buffer.text()
        );
    }

    #[test]
    fn tty_and_non_tty_share_stage_tokens() {
        let tty_buf = Buffer::new();
        let ci_buf = Buffer::new();
        let policy = ProgressPolicy {
            min_visible: Duration::ZERO,
            non_tty_hold: Duration::ZERO,
            first_heartbeat: Duration::from_secs(30),
            heartbeat_every: Duration::from_secs(30),
            max_heartbeats: 1,
        };
        let tty = CliProgressSink::with_writer(Box::new(tty_buf.clone()), true, policy);
        let ci = CliProgressSink::with_writer(Box::new(ci_buf.clone()), false, policy);
        for sink in [&tty, &ci] {
            sink.emit(event(AnalysisProgressStage::LoadingInput));
            sink.emit(event(AnalysisProgressStage::Analyzing));
            sink.emit(event(AnalysisProgressStage::Completed));
        }
        drop(tty);
        drop(ci);
        for token in ["loading_input", "analyzing", "completed"] {
            assert!(tty_buf.text().contains(token));
            assert!(ci_buf.text().contains(token));
        }
        assert!(tty_buf.text().contains('\r'));
        assert!(!ci_buf.text().contains('\r'));
    }

    /// #5348: a terminal stage must join the heartbeat thread at once. The
    /// thread used to `sleep` its whole tick, so every command paid up to
    /// one tick (50 ms) at exit waiting for the join. Negative experiment:
    /// with `thread::sleep(HEARTBEAT_TICK)` restored (and no unpark), a
    /// trial timed once the thread has signalled its wait owes nearly the
    /// whole tick unless the test thread itself stalls past the bound
    /// (observed: best of 20 was 49.9 ms against 25 ms).
    #[test]
    fn terminal_stage_joins_the_heartbeat_thread_without_waiting_out_a_tick() {
        let bound = HEARTBEAT_TICK / 2;
        // A sleeping heartbeat thread can never come in under the bound, so
        // more attempts cost no discrimination and absorb a loaded runner.
        let mut best = Duration::MAX;
        for _ in 0..20 {
            if best < bound {
                break;
            }
            let sink =
                CliProgressSink::with_writer(Box::new(Buffer::new()), false, non_tty_policy());
            sink.emit(event(AnalysisProgressStage::Analyzing));
            {
                let slot = sink
                    .inner
                    .heartbeat
                    .lock()
                    .unwrap_or_else(std::sync::PoisonError::into_inner);
                assert!(
                    slot.is_some(),
                    "a non-terminal stage must start the heartbeat thread"
                );
            }
            // Time only a join of a thread that has reached its wait: a
            // thread stopped before its loop starts exits at once whether
            // it parks or sleeps, so such a sample cannot discriminate.
            let ready_by = Instant::now() + Duration::from_secs(10);
            while !sink.inner.heartbeat_waiting.load(Ordering::Acquire) {
                assert!(
                    Instant::now() < ready_by,
                    "heartbeat thread never reached its wait"
                );
                thread::yield_now();
            }
            let started = Instant::now();
            sink.emit(event(AnalysisProgressStage::Completed));
            best = best.min(started.elapsed());
            let slot = sink
                .inner
                .heartbeat
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            assert!(
                slot.is_none(),
                "a terminal stage must join the heartbeat thread"
            );
        }
        assert!(
            best < bound,
            "terminal stage took {best:?} to stop the heartbeat; bound {bound:?}"
        );
    }

    #[test]
    fn user_fixable_failure_projects_no_failed_line_but_genuine_failure_still_does() {
        let buffer = Buffer::new();
        let sink = CliProgressSink::with_writer(Box::new(buffer.clone()), false, non_tty_policy());
        sink.emit(event(AnalysisProgressStage::LoadingInput));
        sink.user_fixable_failure();
        sink.emit(event(AnalysisProgressStage::Failed));
        let text = buffer.text();
        assert!(text.contains("ripr progress: loading_input [diff]"));
        assert!(!text.contains("failed"), "#9922: got {text:?}");
        assert!(!text.contains("completed"));
    }

    #[test]
    fn held_success_then_user_fixable_refusal_prints_no_failed_line_but_unflagged_drop_does() {
        let flagged = Buffer::new();
        {
            let sink =
                CliProgressSink::with_writer(Box::new(flagged.clone()), false, non_tty_policy());
            sink.hold_success_terminal();
            sink.emit(event(AnalysisProgressStage::BuildingOutput));
            sink.emit(event(AnalysisProgressStage::Completed));
            sink.user_fixable_failure();
        }
        let text = flagged.text();
        assert!(!text.contains("failed"), "got {text:?}");
        assert!(!text.contains("completed"), "got {text:?}");

        let control = Buffer::new();
        {
            let sink =
                CliProgressSink::with_writer(Box::new(control.clone()), false, non_tty_policy());
            sink.hold_success_terminal();
            sink.emit(event(AnalysisProgressStage::BuildingOutput));
            sink.emit(event(AnalysisProgressStage::Completed));
        }
        assert!(control.text().contains("ripr progress: failed [diff]"));
    }

    #[test]
    fn failure_terminal_never_emits_completed() {
        let buffer = Buffer::new();
        let sink = CliProgressSink::with_writer(Box::new(buffer.clone()), false, non_tty_policy());
        sink.emit(event(AnalysisProgressStage::LoadingInput));
        sink.emit(event(AnalysisProgressStage::Failed));
        sink.emit(event(AnalysisProgressStage::Completed));
        let text = buffer.text();
        assert!(text.contains("ripr progress: failed [diff]"));
        assert!(!text.contains("completed"));
        assert_eq!(text.matches("ripr progress: failed").count(), 1);
    }

    #[test]
    fn tty_suppressed_stage_becomes_visible_once_min_visible_elapses() {
        let buffer = Buffer::new();
        let policy = ProgressPolicy {
            min_visible: Duration::from_millis(40),
            non_tty_hold: Duration::ZERO,
            first_heartbeat: Duration::from_secs(2),
            heartbeat_every: Duration::from_millis(40),
            max_heartbeats: 2,
        };
        let sink = CliProgressSink::with_writer(Box::new(buffer.clone()), true, policy);
        sink.emit(event(AnalysisProgressStage::Analyzing));
        assert!(
            !buffer.text().contains("ripr progress:"),
            "TTY must stay silent before min_visible: {}",
            buffer.text()
        );
        thread::sleep(Duration::from_millis(50));
        CliProgressSink::heartbeat_tick(&sink.inner);
        let revealed = buffer.text();
        assert!(
            revealed.contains("analyzing"),
            "active TTY stage must appear after min_visible: {revealed}"
        );
        assert!(
            !revealed.contains("still active"),
            "heartbeat must wait for first_heartbeat: {revealed}"
        );
        thread::sleep(Duration::from_secs(2));
        CliProgressSink::heartbeat_tick(&sink.inner);
        let beating = buffer.text();
        assert!(
            beating.contains("still active after"),
            "blocked TTY stage must heartbeat after first_heartbeat: {beating}"
        );
        sink.emit(event(AnalysisProgressStage::Completed));
    }

    #[test]
    fn tty_overwrite_clears_a_longer_previous_line() {
        let buffer = Buffer::new();
        let policy = ProgressPolicy {
            min_visible: Duration::ZERO,
            non_tty_hold: Duration::ZERO,
            first_heartbeat: Duration::from_secs(30),
            heartbeat_every: Duration::from_secs(30),
            max_heartbeats: 1,
        };
        let sink = CliProgressSink::with_writer(Box::new(buffer.clone()), true, policy);
        sink.emit(event(AnalysisProgressStage::BuildingOutput));
        {
            let mut projection = CliProgressSink::lock_state(&sink.inner);
            let long = format_heartbeat_line(AnalysisProgressStage::BuildingOutput, "10m");
            assert!(
                long.chars().count()
                    > format_stage_line(
                        AnalysisProgressStage::Completed,
                        AnalysisProgressScope::Diff
                    )
                    .chars()
                    .count(),
                "control requires a longer heartbeat than completed: {long}"
            );
            CliProgressSink::write_line(&mut projection, &long);
        }
        sink.emit(event(AnalysisProgressStage::Completed));
        drop(sink);
        let visible = tty_visible_line(&buffer.text());
        assert!(
            visible.contains("completed"),
            "TTY successor must show completed: {visible:?}"
        );
        assert!(
            !visible.contains("still active"),
            "longer heartbeat suffix must not remain: {visible:?}"
        );
        assert!(
            !visible.contains("10m"),
            "elapsed class from the prior line must not remain: {visible:?}"
        );
    }

    #[test]
    fn held_completed_waits_for_command_commit() {
        let buffer = Buffer::new();
        let sink = CliProgressSink::with_writer(Box::new(buffer.clone()), false, non_tty_policy());
        sink.hold_success_terminal();
        sink.emit(event(AnalysisProgressStage::Analyzing));
        sink.emit(event(AnalysisProgressStage::Completed));
        let held = buffer.text();
        assert!(
            held.contains("analyzing"),
            "non-terminal stages still project while success is held: {held}"
        );
        assert!(
            !held.contains("completed"),
            "producer completed must not render before command commit: {held}"
        );
        sink.commit_success();
        let committed = buffer.text();
        assert!(
            committed.contains("ripr progress: completed [diff]"),
            "commit must project completed: {committed}"
        );
        assert!(!committed.contains("failed"));
    }

    #[test]
    fn drop_without_commit_converts_held_completed_to_failed() {
        let buffer = Buffer::new();
        let sink = CliProgressSink::with_writer(Box::new(buffer.clone()), false, non_tty_policy());
        sink.hold_success_terminal();
        sink.emit(event(AnalysisProgressStage::Analyzing));
        sink.emit(event(AnalysisProgressStage::Completed));
        drop(sink);
        let text = buffer.text();
        assert!(
            text.contains("ripr progress: failed [diff]"),
            "Drop must fail-close a held success terminal: {text}"
        );
        assert!(!text.contains("completed"));
    }

    #[test]
    fn abandon_projects_cancelled_and_ignores_later_worker_events() {
        let buffer = Buffer::new();
        let sink = CliProgressSink::with_writer(Box::new(buffer.clone()), false, non_tty_policy());
        sink.hold_success_terminal();
        sink.emit(event(AnalysisProgressStage::Analyzing));
        sink.abandon();
        // An abandoned worker that wakes later must not reopen the run.
        sink.emit(event(AnalysisProgressStage::BuildingOutput));
        sink.emit(event(AnalysisProgressStage::Completed));
        let text = buffer.text();
        assert!(
            text.contains("ripr progress: cancelled [diff]"),
            "abandon must close the run as cancelled: {text}"
        );
        assert!(!text.contains("building_output"), "{text}");
        assert!(!text.contains("completed"), "{text}");
    }

    /// #5444: a deadline that fires before the worker's first stage still
    /// closes the run with one `cancelled` line at the caller's scope, and a
    /// worker terminal that lands before the controller acts is not doubled.
    #[test]
    fn abandon_with_scope_closes_a_run_the_worker_never_started() {
        let buffer = Buffer::new();
        let sink = CliProgressSink::with_writer(Box::new(buffer.clone()), false, non_tty_policy());
        sink.hold_success_terminal();
        sink.abandon_with_scope(AnalysisProgressScope::Repo);
        sink.emit(event(AnalysisProgressStage::LoadingInput));
        sink.emit(event(AnalysisProgressStage::Cancelled));
        assert_eq!(buffer.text(), "ripr progress: cancelled [repo]\n");

        let buffer = Buffer::new();
        let sink = CliProgressSink::with_writer(Box::new(buffer.clone()), false, non_tty_policy());
        sink.emit(event(AnalysisProgressStage::Analyzing));
        sink.emit(event(AnalysisProgressStage::Cancelled));
        sink.abandon_with_scope(AnalysisProgressScope::Repo);
        let text = buffer.text();
        assert_eq!(
            text.matches("ripr progress: cancelled").count(),
            1,
            "{text}"
        );
    }

    #[test]
    fn tty_overwrite_pads_to_the_longest_prior_line() {
        let long = format_heartbeat_line(AnalysisProgressStage::BuildingOutput, "10m");
        let short = format_stage_line(
            AnalysisProgressStage::Completed,
            AnalysisProgressScope::Diff,
        );
        let (first, width) = tty_overwrite(&long, 0);
        let (second, _) = tty_overwrite(&short, width);
        let visible = tty_visible_line(&format!("{first}{second}"));
        assert!(visible.contains("completed"));
        assert!(!visible.contains("still active"));
        assert!(!visible.contains("10m"));
        assert_eq!(width, long.chars().count());
    }

    /// Drive one non-TTY run on a fake clock under STANDARD (2s hold).
    fn held_run(run_ms: u64, terminal: AnalysisProgressStage) -> String {
        let buffer = Buffer::new();
        let (clock, now) = FakeClock::start();
        let sink = CliProgressSink::with_writer_and_clock(
            Box::new(buffer.clone()),
            false,
            ProgressPolicy::STANDARD,
            now,
        );
        sink.hold_success_terminal();
        sink.stop_heartbeat();
        sink.emit(event(AnalysisProgressStage::LoadingInput));
        sink.emit(event(AnalysisProgressStage::Analyzing));
        clock.advance_millis(run_ms);
        CliProgressSink::heartbeat_tick(&sink.inner);
        sink.emit(event(terminal));
        sink.commit_success();
        drop(sink);
        buffer.text()
    }

    #[test]
    fn non_tty_fast_run_prints_no_progress_including_completed() {
        let text = held_run(1_999, AnalysisProgressStage::Completed);
        assert_eq!(text, "", "a sub-threshold non-TTY run must be silent");
    }

    #[test]
    fn non_tty_run_past_the_hold_still_prints_stage_and_completed() {
        let text = held_run(2_000, AnalysisProgressStage::Completed);
        assert_eq!(
            text, "ripr progress: analyzing [diff]\nripr progress: completed [diff]\n",
            "the current stage appears once the hold elapses, no doubled heartbeat"
        );
    }

    #[test]
    fn non_tty_held_stream_heartbeats_one_interval_after_disclosure() {
        // STANDARD on a non-TTY stream: the stage line discloses the run at
        // 2s, and the first heartbeat waits a full `heartbeat_every` (8s)
        // after it, then repeats on that cadence.
        let buffer = Buffer::new();
        let (clock, now) = FakeClock::start();
        let sink = CliProgressSink::with_writer_and_clock(
            Box::new(buffer.clone()),
            false,
            ProgressPolicy::STANDARD,
            now,
        );
        sink.stop_heartbeat();
        sink.emit(event(AnalysisProgressStage::LoadingInput));
        sink.emit(event(AnalysisProgressStage::Analyzing));
        clock.advance_millis(1_900);
        CliProgressSink::heartbeat_tick(&sink.inner);
        assert_eq!(buffer.text(), "", "held before 2s");
        clock.advance_millis(200);
        CliProgressSink::heartbeat_tick(&sink.inner);
        let disclosed = "ripr progress: analyzing [diff]\n";
        assert_eq!(buffer.text(), disclosed, "stage line only at disclosure");
        clock.advance_millis(7_900);
        CliProgressSink::heartbeat_tick(&sink.inner);
        assert_eq!(buffer.text(), disclosed, "no heartbeat inside the interval");
        clock.advance_millis(200);
        CliProgressSink::heartbeat_tick(&sink.inner);
        let first = format!("{disclosed}ripr progress: analyzing still active after 10s\n");
        assert_eq!(buffer.text(), first, "first heartbeat one interval later");
        clock.advance_millis(7_900);
        CliProgressSink::heartbeat_tick(&sink.inner);
        assert_eq!(buffer.text(), first, "throttled to heartbeat_every");
        clock.advance_millis(200);
        CliProgressSink::heartbeat_tick(&sink.inner);
        assert_eq!(
            buffer.text(),
            format!("{first}ripr progress: analyzing still active after 10s\n"),
            "heartbeats keep the 8s cadence"
        );
    }

    #[test]
    fn non_tty_success_past_the_hold_between_ticks_discloses_the_stage() {
        // No heartbeat tick lands between crossing 2s and completing: the
        // held stage still precedes `completed`.
        let buffer = Buffer::new();
        let (clock, now) = FakeClock::start();
        let sink = CliProgressSink::with_writer_and_clock(
            Box::new(buffer.clone()),
            false,
            ProgressPolicy::STANDARD,
            now,
        );
        sink.hold_success_terminal();
        sink.stop_heartbeat();
        sink.emit(event(AnalysisProgressStage::Analyzing));
        clock.advance_millis(1_999);
        sink.emit(event(AnalysisProgressStage::BuildingOutput));
        assert_eq!(
            buffer.text(),
            "",
            "building output is still inside the hold"
        );
        clock.advance_millis(2);
        sink.emit(event(AnalysisProgressStage::Completed));
        sink.commit_success();
        drop(sink);
        assert_eq!(
            buffer.text(),
            "ripr progress: building_output [diff]\nripr progress: completed [diff]\n"
        );
    }

    #[test]
    fn non_tty_fast_failure_keeps_stage_context_before_failed() {
        let text = held_run(300, AnalysisProgressStage::Failed);
        assert_eq!(
            text,
            "ripr progress: analyzing [diff]\nripr progress: failed [diff]\n"
        );
    }

    #[test]
    fn progress_env_zeroes_the_non_tty_hold_and_only_there() {
        let std = ProgressPolicy::STANDARD;
        assert_eq!(
            policy_with_progress_env(std, false, Some("1")).non_tty_hold,
            Duration::ZERO
        );
        for env in [None, Some(""), Some("0"), Some("false")] {
            assert_eq!(
                policy_with_progress_env(std, false, env).non_tty_hold,
                std.non_tty_hold
            );
        }
        assert_eq!(policy_with_progress_env(std, true, Some("1")), std);
        // Forced stream: a fast run prints immediately.
        let buffer = Buffer::new();
        let sink = CliProgressSink::with_writer(
            Box::new(buffer.clone()),
            false,
            policy_with_progress_env(std, false, Some("1")),
        );
        sink.stop_heartbeat();
        sink.emit(event(AnalysisProgressStage::LoadingInput));
        assert_eq!(buffer.text(), "ripr progress: loading_input [diff]\n");
    }

    #[test]
    fn rendering_failure_is_isolated() {
        let sink = CliProgressSink::with_writer(Box::new(BrokenWriter), false, non_tty_policy());
        sink.emit(event(AnalysisProgressStage::Analyzing));
        sink.emit(event(AnalysisProgressStage::Completed));
    }

    #[test]
    fn heartbeat_is_throttled_and_bounded() {
        let buffer = Buffer::new();
        let sink = CliProgressSink::with_writer(Box::new(buffer.clone()), false, non_tty_policy());
        sink.emit(event(AnalysisProgressStage::Analyzing));
        let deadline = Instant::now() + Duration::from_millis(2500);
        while Instant::now() < deadline {
            if buffer.text().matches("still active after").count() >= 2 {
                break;
            }
            thread::sleep(Duration::from_millis(50));
        }
        let during = buffer.text();
        assert!(
            during.contains("still active after"),
            "blocked stage must heartbeat, got: {during:?}"
        );
        sink.emit(event(AnalysisProgressStage::Completed));
        drop(sink);
        let heartbeats = during.matches("still active after").count();
        assert!(heartbeats <= 4, "heartbeat ceiling exceeded: {heartbeats}");
        assert!(!during.contains('%'));
        assert!(!during.contains('\u{1b}'));
    }

    #[test]
    fn standard_heartbeat_spans_long_repo_walks_without_a_ten_second_gap() {
        // #4957: the STANDARD policy is time-throttled, not count-capped. A
        // repo stage held open far past the old 16-heartbeat stop (~32s) must
        // keep emitting, and no 10s window of stage time may stay silent.
        let buffer = Buffer::new();
        let (clock, now) = FakeClock::start();
        let sink = CliProgressSink::with_writer_and_clock(
            Box::new(buffer.clone()),
            false,
            ProgressPolicy {
                // Heartbeat cadence only: the quiet window is pinned by the
                // `non_tty_*` tests above.
                non_tty_hold: Duration::ZERO,
                ..ProgressPolicy::STANDARD
            },
            now,
        );
        sink.emit(AnalysisProgressEvent {
            stage: AnalysisProgressStage::Analyzing,
            scope: AnalysisProgressScope::Repo,
            completed_units: None,
            total_units: None,
            elapsed_ms: 0,
        });
        // Take over the tick loop so emission times are exactly the fake
        // instants this test drives.
        sink.stop_heartbeat();
        let heartbeat_count = |buffer: &Buffer| buffer.text().matches("still active after").count();
        let mut emitted_at_ms: Vec<u64> = Vec::new();
        let mut previous = heartbeat_count(&buffer);
        // Ten minutes of a cold full-repo walk, ticked once per fake second.
        for _ in 0..600 {
            clock.advance_millis(1_000);
            CliProgressSink::heartbeat_tick(&sink.inner);
            let current = heartbeat_count(&buffer);
            if current > previous {
                emitted_at_ms.push(clock.millis());
                previous = current;
            }
        }
        // Liveness continues far past where the old count cap went silent.
        assert!(
            emitted_at_ms.len() > 16,
            "heartbeat must outlive the old 16-line cap: {} lines in 10m",
            emitted_at_ms.len()
        );
        // First heartbeat keeps the pinned 2s first_heartbeat contract.
        assert_eq!(
            emitted_at_ms.first(),
            Some(&2_000),
            "first heartbeat must land at first_heartbeat: {emitted_at_ms:?}"
        );
        // No silence gap between consecutive heartbeats (or before the first)
        // may exceed 10 seconds of stage time.
        let mut last = 0u64;
        let mut worst_gap_ms = 0u64;
        for at in &emitted_at_ms {
            worst_gap_ms = worst_gap_ms.max(at - last);
            last = *at;
        }
        assert!(
            worst_gap_ms <= 10_000,
            "silence gap exceeded 10s of stage time: {worst_gap_ms}ms"
        );
        // The elapsed class keeps advancing on the long walk.
        let text = buffer.text();
        assert!(
            text.contains("still active after 5m"),
            "heartbeat class must advance on a minutes-long walk: {text}"
        );
        for line in text.lines() {
            assert!(progress_line_is_safe(line), "unsafe progress line: {line}");
        }
        sink.emit(event(AnalysisProgressStage::Completed));
        drop(sink);
    }

    #[test]
    fn unsafe_constructed_lines_are_rejected() {
        assert!(!progress_line_is_safe(
            "ripr progress: analyzing /tmp/secret.rs"
        ));
        assert!(!progress_line_is_safe("ripr progress: analyzing 40%"));
        assert!(!progress_line_is_safe("ripr progress: analyzing eta 12s"));
        assert!(!progress_line_is_safe("warning: something else"));
        assert!(progress_line_is_safe("ripr progress: analyzing [diff]"));
        assert!(progress_line_is_safe(
            "ripr progress: analyzing still active after 2s"
        ));
        assert!(progress_line_is_safe(
            "ripr progress: analyzing [repo] processed_500_of_10000"
        ));
        assert!(progress_line_is_safe(
            "ripr progress: analyzing processed_500_of_10000 still active after 2s"
        ));
    }

    #[test]
    fn elapsed_class_is_bucketed_not_raw_millis() {
        assert_eq!(elapsed_class(Duration::from_millis(1999)), None);
        assert_eq!(elapsed_class(Duration::from_secs(2)), Some("2s"));
        assert_eq!(elapsed_class(Duration::from_millis(4999)), Some("2s"));
        assert_eq!(elapsed_class(Duration::from_secs(5)), Some("5s"));
        assert_eq!(elapsed_class(Duration::from_secs(90)), Some("1m"));
    }

    #[test]
    fn projection_tokens_cover_the_closed_producer_vocabulary() {
        assert_eq!(
            stage_token(AnalysisProgressStage::LoadingInput),
            "loading_input"
        );
        assert_eq!(stage_token(AnalysisProgressStage::Analyzing), "analyzing");
        assert_eq!(
            stage_token(AnalysisProgressStage::BuildingOutput),
            "building_output"
        );
        assert_eq!(stage_token(AnalysisProgressStage::Completed), "completed");
        assert_eq!(stage_token(AnalysisProgressStage::Cancelled), "cancelled");
        assert_eq!(stage_token(AnalysisProgressStage::Failed), "failed");
        assert_eq!(scope_token(AnalysisProgressScope::Diff), "diff");
        assert_eq!(scope_token(AnalysisProgressScope::Worktree), "worktree");
        assert_eq!(scope_token(AnalysisProgressScope::Repo), "repo");
        assert!(!stage_is_terminal(AnalysisProgressStage::Analyzing));
        assert!(stage_is_terminal(AnalysisProgressStage::Cancelled));
        assert!(stage_is_success_terminal(AnalysisProgressStage::Completed));
        assert!(!stage_is_success_terminal(AnalysisProgressStage::Failed));
        assert!(!stage_is_success_terminal(AnalysisProgressStage::Cancelled));
        assert_eq!(
            format_stage_line(
                AnalysisProgressStage::Analyzing,
                AnalysisProgressScope::Worktree
            ),
            "ripr progress: analyzing [worktree]"
        );
        assert_eq!(
            format_stage_line(
                AnalysisProgressStage::Completed,
                AnalysisProgressScope::Repo
            ),
            "ripr progress: completed [repo]"
        );
    }

    #[test]
    fn cancelled_terminal_never_emits_completed() {
        let buffer = Buffer::new();
        let sink = CliProgressSink::with_writer(Box::new(buffer.clone()), false, non_tty_policy());
        sink.emit(event(AnalysisProgressStage::Analyzing));
        sink.emit(event(AnalysisProgressStage::Cancelled));
        sink.emit(event(AnalysisProgressStage::Completed));
        let text = buffer.text();
        assert!(text.contains("ripr progress: cancelled [diff]"));
        assert!(!text.contains("completed"));
        assert_eq!(text.matches("ripr progress: cancelled").count(), 1);
    }

    #[test]
    fn tty_short_failure_still_projects_failed() {
        let buffer = Buffer::new();
        let policy = ProgressPolicy {
            min_visible: Duration::from_secs(30),
            non_tty_hold: Duration::ZERO,
            first_heartbeat: Duration::from_secs(30),
            heartbeat_every: Duration::from_secs(30),
            max_heartbeats: 1,
        };
        let sink = CliProgressSink::with_writer(Box::new(buffer.clone()), true, policy);
        sink.emit(event(AnalysisProgressStage::LoadingInput));
        sink.emit(event(AnalysisProgressStage::Failed));
        drop(sink);
        let text = buffer.text();
        assert!(
            text.contains("failed"),
            "non-success terminals must remain visible on a short TTY run: {text}"
        );
        assert!(!text.contains("completed"));
    }

    /// The ~170-character reverse-dependency disclosure from
    /// `path_dependencies::scope_disclosure` (`Unavailable`). It is longer
    /// than any STANDARD progress line, so an overwrite that only tracks
    /// progress width leaves its tail on screen.
    const LONG_UNAVAILABLE_NOTICE: &str = "ripr: path-dependency graph status is unavailable: \
         no local Cargo.toml manifest was found, so reverse-dependency \
         diff-scope expansion did not run and the diff scope stays the \
         changed packages";

    fn tty_immediate_policy() -> ProgressPolicy {
        ProgressPolicy {
            min_visible: Duration::ZERO,
            non_tty_hold: Duration::ZERO,
            first_heartbeat: Duration::from_secs(2),
            heartbeat_every: Duration::from_secs(8),
            max_heartbeats: u32::MAX,
        }
    }

    #[test]
    fn tty_notice_does_not_glue_onto_the_held_open_progress_line() {
        let buffer = Buffer::new();
        let sink =
            CliProgressSink::with_writer(Box::new(buffer.clone()), true, tty_immediate_policy());
        sink.emit(event(AnalysisProgressStage::Analyzing));
        let before = buffer.text();
        assert!(
            before.contains('\r'),
            "control requires a held-open TTY row: {before:?}"
        );
        assert!(
            !before.contains('\n'),
            "control requires the TTY row to still be open: {before:?}"
        );
        sink.notice(LONG_UNAVAILABLE_NOTICE);
        sink.emit(event(AnalysisProgressStage::BuildingOutput));
        drop(sink);
        let text = buffer.text();
        assert!(
            !text.contains("[diff]ripr:"),
            "notice must not append onto the open progress row: {text:?}"
        );
        let notice_line = text
            .lines()
            .find(|line| line.contains("path-dependency graph status is unavailable"))
            .unwrap_or("");
        assert_eq!(
            notice_line.trim_end(),
            LONG_UNAVAILABLE_NOTICE,
            "notice must occupy its own line: {text:?}"
        );
        assert!(
            notice_line.chars().count()
                > format_stage_line(
                    AnalysisProgressStage::Analyzing,
                    AnalysisProgressScope::Diff
                )
                .chars()
                .count(),
            "control requires a notice longer than the progress row"
        );
    }

    #[test]
    fn tty_notice_survives_a_shorter_successor_progress_overwrite() {
        let buffer = Buffer::new();
        let sink =
            CliProgressSink::with_writer(Box::new(buffer.clone()), true, tty_immediate_policy());
        sink.emit(event(AnalysisProgressStage::Analyzing));
        sink.notice(LONG_UNAVAILABLE_NOTICE);
        sink.emit(event(AnalysisProgressStage::BuildingOutput));
        drop(sink);
        let text = buffer.text();
        assert!(
            text.contains(LONG_UNAVAILABLE_NOTICE),
            "the full notice must remain after a shorter progress overwrite: {text:?}"
        );
        assert!(
            !text.contains("[diff]ripr:"),
            "finishing the TTY row first is what keeps a later \\r from sharing the notice's line: {text:?}"
        );
        let visible = tty_visible_line(&text);
        assert!(
            visible.contains("building_output"),
            "successor progress must be the live TTY row: {visible:?}"
        );
        assert!(
            !visible.contains("unavailable"),
            "notice tail must not remain on the overwritten progress row: {visible:?}"
        );
        assert!(
            !visible.contains("Cargo.toml"),
            "notice tail past progress width must not remain: {visible:?}"
        );
    }

    #[test]
    fn non_tty_notice_stays_newline_delimited_without_cr() {
        let buffer = Buffer::new();
        let sink = CliProgressSink::with_writer(Box::new(buffer.clone()), false, non_tty_policy());
        sink.emit(event(AnalysisProgressStage::Analyzing));
        sink.notice(LONG_UNAVAILABLE_NOTICE);
        sink.emit(event(AnalysisProgressStage::BuildingOutput));
        sink.emit(event(AnalysisProgressStage::Completed));
        drop(sink);
        let text = buffer.text();
        assert!(
            !text.contains('\r'),
            "non-TTY output must stay CR-free: {text:?}"
        );
        assert_eq!(
            text,
            format!(
                "ripr progress: analyzing [diff]\n{LONG_UNAVAILABLE_NOTICE}\n\
                 ripr progress: building_output [diff]\nripr progress: completed [diff]\n"
            ),
            "non-TTY progress wording and delimiters must be unchanged aside from the notice line"
        );
    }

    #[test]
    fn heartbeat_after_notice_starts_a_new_in_place_line() {
        let buffer = Buffer::new();
        let (clock, now) = FakeClock::start();
        let sink = CliProgressSink::with_writer_and_clock(
            Box::new(buffer.clone()),
            true,
            tty_immediate_policy(),
            now,
        );
        sink.emit(event(AnalysisProgressStage::Analyzing));
        sink.stop_heartbeat();
        sink.notice(LONG_UNAVAILABLE_NOTICE);
        clock.advance_millis(2_000);
        CliProgressSink::heartbeat_tick(&sink.inner);
        drop(sink);
        let text = buffer.text();
        assert!(
            text.contains(&format!("\n{LONG_UNAVAILABLE_NOTICE}\n")),
            "heartbeat must not eat the notice: {text:?}"
        );
        assert!(
            !text.contains("[diff]ripr:"),
            "heartbeat must not glue onto the notice: {text:?}"
        );
        assert!(
            text.contains("still active after 2s"),
            "progress must resume after the notice: {text:?}"
        );
        let visible = tty_visible_line(&text);
        assert!(
            visible.contains("still active after 2s"),
            "resumed heartbeat is the live TTY row: {visible:?}"
        );
        assert!(
            !visible.contains("unavailable"),
            "notice must not remain on the heartbeat row: {visible:?}"
        );
    }

    #[test]
    fn shadowed_eprintln_finishes_the_open_tty_row_through_the_active_sink() -> Result<(), String> {
        const TEST: &str =
            "cli::progress::tests::shadowed_eprintln_finishes_the_open_tty_row_through_the_active_sink";
        // Only install an owner in a harness running this test alone. Other
        // in-process CLI tests also install owners through `for_stderr`.
        let mut child = progress_probe(TEST)?;
        child.arg("--format=pretty");
        if !child.get_args().eq(std::env::args_os().skip(1)) {
            let output = child
                .output()
                .map_err(|err| format!("spawn isolated stderr owner test: {err}"))?;
            let stdout = String::from_utf8_lossy(&output.stdout);
            let stderr = String::from_utf8_lossy(&output.stderr);
            let pass = format!("test {TEST} ... ok");
            assert!(
                output.status.success() && stdout.lines().any(|line| line == pass),
                "isolated stderr owner test must run and pass: {stdout}\n{stderr}"
            );
            return Ok(());
        }

        let buffer = Buffer::new();
        let sink =
            CliProgressSink::with_writer(Box::new(buffer.clone()), true, tty_immediate_policy());
        sink.install_as_stderr_notice_owner();
        sink.emit(event(AnalysisProgressStage::Analyzing));
        eprintln!("{LONG_UNAVAILABLE_NOTICE}");
        sink.emit(event(AnalysisProgressStage::BuildingOutput));
        let text = buffer.text();
        assert!(
            text.contains(LONG_UNAVAILABLE_NOTICE),
            "shadowed eprintln must write through the active sink: {text:?}"
        );
        assert!(
            !text.contains("[diff]ripr:"),
            "shadowed eprintln must finish the TTY row first: {text:?}"
        );
        assert!(
            try_emit_notice("ripr: second notice"),
            "an installed owner must claim try_emit_notice"
        );
        assert!(
            buffer.text().contains("ripr: second notice"),
            "try_emit_notice must use the sink writer"
        );
        Ok(())
    }

    // Probe child for `stderr_progress_is_captured_in_test_builds`: the real
    // `for_stderr` sink projects stages exactly as an in-process `check` does.
    // Inside a captured harness run the lines must land in libtest's capture
    // buffer (dropped for a passing test), never on the child's piped stderr.
    #[test]
    fn stderr_capture_probe_projects_progress() {
        let sink = CliProgressSink::for_stderr(false, non_tty_policy());
        sink.emit(event(AnalysisProgressStage::LoadingInput));
        sink.emit(event(AnalysisProgressStage::Failed));
    }

    fn progress_probe(test: &str) -> Result<std::process::Command, String> {
        let harness = std::env::current_exe()
            .map_err(|err| format!("resolve the current test harness: {err}"))?;
        let mut command = std::process::Command::new(&harness);
        command
            .args(["--exact", test, "--test-threads=1"])
            .env_remove("RUST_TEST_NOCAPTURE");
        Ok(command)
    }

    /// RIPR-SPEC-0185: default human commands on a pipe wire a non-TTY
    /// sink and keep successful runs silent inside the hold.
    #[test]
    fn fast_human_pipe_holds_check_and_explain_progress() -> Result<(), Box<dyn std::error::Error>>
    {
        const TEST: &str = "cli::progress::tests::fast_human_pipe_holds_check_and_explain_progress";
        const CHILD: &str = "RIPR_TEST_HUMAN_PROGRESS_CHILD";
        const COMPLETED: &str = "human check and explain completed with a frozen progress clock";
        if std::env::var_os(CHILD).is_none() {
            let output = progress_probe(TEST)?
                .arg("--nocapture")
                .env(CHILD, "1")
                .env_remove(QUIET_ENV)
                .env_remove(PROGRESS_ENV)
                .env_remove(VERBOSE_ENV)
                .output()?;
            let stdout = String::from_utf8_lossy(&output.stdout);
            let stderr = String::from_utf8_lossy(&output.stderr);
            assert!(
                output.status.success() && stdout.lines().any(|line| line == COMPLETED),
                "both commands must finish in the piped child: {stdout}\n{stderr}"
            );
            assert!(
                !stderr.contains(PROGRESS_PREFIX) && !stdout.contains(PROGRESS_PREFIX),
                "the real commands must hold all progress at zero elapsed time: {stdout}\n{stderr}"
            );
            return Ok(());
        }

        assert!(!io::IsTerminal::is_terminal(&io::stderr()));
        let fixture = tempfile::tempdir()?;
        let root = fixture.path();
        std::fs::create_dir(root.join("src"))?;
        std::fs::write(
            root.join("Cargo.toml"),
            "[package]\nname = \"progress-fixture\"\nversion = \"0.1.0\"\nedition = \"2024\"\n[workspace]\n",
        )?;
        std::fs::write(
            root.join("src/lib.rs"),
            "pub fn over_threshold(amount: i32, threshold: i32) -> bool {\n    amount >= threshold\n}\n",
        )?;
        let diff = root.join("change.diff");
        std::fs::write(
            &diff,
            "diff --git a/src/lib.rs b/src/lib.rs\n--- a/src/lib.rs\n+++ b/src/lib.rs\n@@ -1,3 +1,3 @@\n pub fn over_threshold(amount: i32, threshold: i32) -> bool {\n-    amount > threshold\n+    amount >= threshold\n }\n",
        )?;
        let root_arg = root.display().to_string();
        let diff_arg = diff.display().to_string();
        let run = |command, extra: &[&str]| {
            let args = ["ripr", command, "--root", &root_arg, "--diff", &diff_arg]
                .into_iter()
                .chain(extra.iter().copied())
                .map(str::to_owned)
                .collect();
            FROZEN_STDERR_CLOCK.set(Some(Instant::now()));
            let result = crate::cli::run(args);
            let used_clock = FROZEN_STDERR_CLOCK.take().is_none();
            result?;
            assert!(
                used_clock,
                "{command} must wire its default human progress sink"
            );
            Ok::<(), crate::cli::CommandError>(())
        };
        let artifact = root.join("check.json");
        run(
            "check",
            &["--write-artifact", &artifact.display().to_string()],
        )?;
        let report: crate::app::check_artifact::CheckArtifactV2 =
            serde_json::from_slice(&std::fs::read(artifact)?)?;
        let finding = report
            .findings
            .first()
            .ok_or("check fixture has no findings")?;
        run("explain", &[&finding.id])?;
        println!("{COMPLETED}");
        Ok(())
    }

    // The fail-closed windows-advisory summarizer parses `test NAME ... ok`
    // rows out of the streamed cargo log, where cargo merges the harness's
    // stdout and stderr (#9272). libtest intercepts only the macro output
    // route, so the progress sink's raw `io::stderr()` handle bytes from an
    // in-process command interleaved with a concurrent row and the summarizer
    // refused the whole run (nightly 42342172389, run 2: `test cli::commands::
    // check::gap_ledger_legend_tests::legend_marker_lives_under_the_workspace_
    // output_tree_and_is_written_once ... ripr progress: loading_input [diff]`,
    // 18015 announced vs 18014 observed). The stdout twin is #13303. This pin
    // re-executes this harness as a child with piped output and fails when a
    // progress line escapes capture. Renaming the probe requires renaming its
    // exact name here with it.
    #[test]
    fn stderr_progress_is_captured_in_test_builds() -> Result<(), String> {
        const PROBE: &str = "cli::progress::tests::stderr_capture_probe_projects_progress";
        let output = progress_probe(PROBE)?
            .output()
            .map_err(|err| format!("spawn capture child harness: {err}"))?;
        let stdout = String::from_utf8_lossy(&output.stdout);
        let stderr = String::from_utf8_lossy(&output.stderr);
        if !output.status.success() {
            return Err(format!(
                "capture child harness failed ({}): {stdout}\n{stderr}",
                output.status
            ));
        }
        // The exact success row, not the summary line: `test result: ok`
        // also follows an ignored or filtered-out child.
        if !stdout.contains(&format!("test {PROBE} ... ok")) {
            return Err(format!(
                "the pinned probe did not pass in the child harness (rename it here with the source): {stdout}"
            ));
        }
        if stdout.contains(PROGRESS_PREFIX) || stderr.contains(PROGRESS_PREFIX) {
            return Err(format!(
                "progress lines escaped libtest capture into the child harness output; the test-build \
                 stderr sink must keep the capture-aware macro route (see CliProgressSink::for_stderr):\n\
                 stdout: {stdout}\nstderr: {stderr}"
            ));
        }
        Ok(())
    }
}

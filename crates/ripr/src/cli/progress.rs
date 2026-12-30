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
pub(crate) use crate::env_progress::QUIET_ENV;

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

pub(crate) fn quiet_env_value(value: Option<&str>) -> bool {
    crate::env_progress::quiet_env_value(value)
}

/// Whether stderr is an interactive terminal for progress purposes, as a pure
/// function of its inputs. A terminal counts unless `TERM=dumb` (a terminal
/// that cannot move the cursor, such as Emacs `M-x shell`) or a CI system is
/// detected: `CI` or `TF_BUILD` set to anything but empty, `0` or `false`.
/// CI jobs that allocate a pseudo-terminal (`docker run -t`, some runners)
/// report a terminal, but their log viewers keep every carriage-return redraw,
/// so one progress row grows into a single line of repeated frames. Cargo
/// makes the same exception for its own progress bar. Off an interactive
/// terminal, progress is written as plain newline-terminated lines, and a
/// machine format silences it unless `RIPR_PROGRESS` asks for it.
pub(crate) fn stderr_interactive_with(
    stderr_is_terminal: bool,
    term: Option<&str>,
    ci: Option<&str>,
    tf_build: Option<&str>,
) -> bool {
    stderr_is_terminal
        && term.is_none_or(|value| value.trim() != "dumb")
        && !env_switch_on(ci)
        && !env_switch_on(tf_build)
}

/// [`stderr_interactive_with`] for this process: the one terminal decision
/// every progress sink and the machine-format silencing share.
pub(crate) fn stderr_interactive() -> bool {
    use std::io::IsTerminal;
    stderr_interactive_with(
        io::stderr().is_terminal(),
        std::env::var("TERM").ok().as_deref(),
        std::env::var("CI").ok().as_deref(),
        std::env::var("TF_BUILD").ok().as_deref(),
    )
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
    if crate::stderr_diagnostics() {
        return quiet_flag || quiet_env_value(std::env::var(QUIET_ENV).ok().as_deref());
    }
    progress_silenced_with(
        quiet_flag,
        std::env::var(QUIET_ENV).ok().as_deref(),
        std::env::var(PROGRESS_ENV).ok().as_deref(),
        machine_format,
        stderr_interactive(),
    )
}

/// Git-selected diff checks on piped machine stderr (#21570): enable the
/// progress stream without `RIPR_PROGRESS` while `--quiet`, `--diff`, and
/// small scoped runs stay on the piped-json silence policy.
pub(crate) fn check_enables_piped_git_base_progress_with(
    quiet: bool,
    quiet_env: Option<&str>,
    machine_format: bool,
    base_explicitly_provided: bool,
    diff_file: bool,
    candidate_tree: bool,
    stderr_is_terminal: bool,
    progress_env: Option<&str>,
) -> bool {
    if quiet || quiet_env_value(quiet_env) {
        return false;
    }
    machine_format
        && base_explicitly_provided
        && !diff_file
        && !candidate_tree
        && !stderr_is_terminal
        && !env_switch_on(progress_env)
}

pub(crate) fn check_enables_piped_git_base_progress(
    quiet: bool,
    machine_format: bool,
    base_explicitly_provided: bool,
    diff_file: bool,
    candidate_tree: bool,
) -> bool {
    check_enables_piped_git_base_progress_with(
        quiet,
        std::env::var(QUIET_ENV).ok().as_deref(),
        machine_format,
        base_explicitly_provided,
        diff_file,
        candidate_tree,
        stderr_interactive(),
        std::env::var(PROGRESS_ENV).ok().as_deref(),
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
    /// When the in-app check pipeline hands terminal completion to the CLI.
    deferred_app_finished_ms: Option<u64>,
    /// Progress and heartbeat lines only; `-v` timing still uses the sink.
    suppress_voluntary_stderr_lines: bool,
    deferred_wall_clock_reported: bool,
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
        let mut policy =
            policy_with_progress_env(policy, tty, std::env::var(PROGRESS_ENV).ok().as_deref());
        // `-v` / `RIPR_VERBOSE`: piped stderr still needs live workspace prep
        // lines on cold large indexes without waiting for `non_tty_hold` (#21570).
        if crate::stderr_diagnostics() {
            policy.non_tty_hold = Duration::ZERO;
        }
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

    /// Hold deferred timing and failure state without `ripr progress:` lines.
    pub(crate) fn suppress_voluntary_stderr_lines(&self) {
        Self::lock_state(&self.inner).suppress_voluntary_stderr_lines = true;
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
        #[cfg(test)]
        {
            ACTIVE_STDERR_OWNER_TEST_SERIAL_GUARD.with(|holder| {
                let mut slot = holder.borrow_mut();
                assert!(
                    slot.is_none(),
                    "stderr owner serial lock already held on this thread"
                );
                *slot = Some(
                    ACTIVE_STDERR_OWNER_TEST_SERIAL
                        .lock()
                        .unwrap_or_else(|poisoned| poisoned.into_inner()),
                );
            });
        }
        *lock_active_stderr_sink() = Some(Arc::downgrade(&self.inner));
    }

    fn uninstall_as_stderr_notice_owner(&self) {
        let mut slot = lock_active_stderr_sink();
        let was_active = slot
            .as_ref()
            .and_then(Weak::upgrade)
            .is_some_and(|current| Arc::ptr_eq(&current, &self.inner));
        if was_active {
            *slot = None;
        }
        #[cfg(test)]
        if was_active {
            ACTIVE_STDERR_OWNER_TEST_SERIAL_GUARD.with(|holder| {
                let mut guard_slot = holder.borrow_mut();
                assert!(
                    guard_slot.is_some(),
                    "active stderr owner dropped serial lock early"
                );
                *guard_slot = None;
            });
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

    /// Discard a held success terminal without projecting `failed`, used when
    /// analysis succeeded and the command stops quietly on a closed stdout
    /// pipe (docs/EXIT_CODES.md, #17037). Finishes any in-place TTY row and
    /// stops the heartbeat.
    pub(crate) fn suppress_held_failure(&self) {
        self.stop_heartbeat();
        let mut projection = Self::lock_state(&self.inner);
        projection.pending_success = None;
        projection.terminal = true;
        Self::finish_in_place(&mut projection);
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
                    deferred_app_finished_ms: None,
                    suppress_voluntary_stderr_lines: false,
                    deferred_wall_clock_reported: false,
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
        if projection.suppress_voluntary_stderr_lines || !progress_line_is_safe(line) {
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
        if projection.terminal {
            return;
        }
        if projection.pending_success.is_some() && projection.deferred_app_finished_ms.is_none() {
            return;
        }
        if projection.suppress_voluntary_stderr_lines {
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
        let line = if projection.deferred_app_finished_ms.is_some()
            && projection.pending_success.is_some()
        {
            format!("{PROGRESS_PREFIX}finalizing still active after {class}")
        } else if projection.completed_units.is_none() && projection.total_units.is_none() {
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
    fn note_app_pipeline_finished_for_deferred_cli(
        &self,
        app_finished_ms: u64,
        scope: AnalysisProgressScope,
    ) {
        let mut projection = Self::lock_state(&self.inner);
        projection.deferred_app_finished_ms = Some(app_finished_ms);
        if projection.hold_success && projection.pending_success.is_none() && !projection.terminal {
            projection.pending_success = Some(AnalysisProgressEvent::boundary(
                AnalysisProgressStage::Completed,
                scope,
                app_finished_ms,
            ));
        }
    }

    fn current_progress_stage(&self) -> Option<AnalysisProgressStage> {
        Self::lock_state(&self.inner).current_stage
    }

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
        Some(Self::unit_emitter_for_stage(
            Arc::clone(&self.inner),
            AnalysisProgressStage::Analyzing,
        ))
    }

    fn workspace_prep_unit_emitter(&self) -> Option<Arc<dyn Fn(u64, u64) + Send + Sync>> {
        Some(Self::unit_emitter_for_stage(
            Arc::clone(&self.inner),
            AnalysisProgressStage::PreparingWorkspace,
        ))
    }
}

impl CliProgressSink {
    fn unit_emitter_for_stage(
        inner: Arc<SinkInner>,
        stage: AnalysisProgressStage,
    ) -> Arc<dyn Fn(u64, u64) + Send + Sync> {
        Arc::new(move |completed, total| {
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
                    stage,
                    scope,
                    completed_units: Some(completed),
                    total_units: Some(total),
                    elapsed_ms,
                },
            );
            if !CliProgressSink::lock_state(&inner).terminal {
                CliProgressSink::start_heartbeat_thread_inner(&inner);
            }
        })
    }

    /// Close a deferred terminal and print end-to-end `-v` timing (#21570).
    pub(crate) fn finish_deferred_wall_clock(
        &self,
        wall_started: std::time::Instant,
        scope: AnalysisProgressScope,
    ) {
        let (terminal, app_finished_ms) = {
            let projection = Self::lock_state(&self.inner);
            (projection.terminal, projection.deferred_app_finished_ms)
        };
        if terminal {
            return;
        }
        let wall_ms = u64::try_from(wall_started.elapsed().as_millis()).unwrap_or(u64::MAX);
        let mut projection = Self::lock_state(&self.inner);
        if projection.deferred_wall_clock_reported {
            return;
        }
        projection.deferred_wall_clock_reported = true;
        if crate::stderr_diagnostics() {
            if let Some(app_ms) = app_finished_ms
                && wall_ms > app_ms
            {
                let gap_ms = wall_ms.saturating_sub(app_ms);
                let _ = writeln!(
                    io::stderr(),
                    "ripr: timing [{}] finalizing took {gap_ms} ms",
                    scope.as_str()
                );
            }
            let _ = writeln!(
                io::stderr(),
                "ripr: timing [{}] completed after {wall_ms} ms total",
                scope.as_str()
            );
        }
        drop(projection);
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

/// Serializes stderr-owner registration in test builds. Parallel lib tests that
/// install or drop an owner shared the process-global `ACTIVE_STDERR_SINK` slot
/// and could steal it between another test's install and a shadowed `eprintln!`
/// (#16463).
#[cfg(test)]
static ACTIVE_STDERR_OWNER_TEST_SERIAL: Mutex<()> = Mutex::new(());

#[cfg(test)]
thread_local! {
    static ACTIVE_STDERR_OWNER_TEST_SERIAL_GUARD: std::cell::RefCell<
        Option<std::sync::MutexGuard<'static, ()>>,
    > = const { std::cell::RefCell::new(None) };
}

#[cfg(test)]
mod tests;

#![cfg(not(ripr_lib_test_skip = "cli"))]
use super::*;
use std::sync::Mutex as StdMutex;

/// #12103: the production sink formats `ripr progress:` only through
/// [`PROGRESS_PREFIX`]. A restated literal in `format_stage_line` or
/// `format_heartbeat_line` would bypass that constant.
#[test]
fn progress_prefix_is_the_only_formatted_progress_literal_in_this_sink() {
    let production = production_source(include_str!("../progress.rs"));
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
        format_heartbeat_line(AnalysisProgressStage::Analyzing, "2s").starts_with(PROGRESS_PREFIX),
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

/// #21570: piped git-base machine check must not bypass `RIPR_QUIET`.
#[test]
fn piped_git_base_progress_respects_ripr_quiet() {
    let prior = std::env::var(QUIET_ENV).ok();
    std::env::set_var(QUIET_ENV, "1");
    assert!(
        !check_enables_piped_git_base_progress(false, true, true, false, false),
        "RIPR_QUIET must block the piped git-base exception"
    );
    match prior {
        Some(value) => std::env::set_var(QUIET_ENV, value),
        None => std::env::remove_var(QUIET_ENV),
    }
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

/// A terminal reached through `TERM=dumb` or a CI system is not an
/// interactive terminal for progress: its viewer keeps every carriage-return
/// redraw. A real terminal with an ordinary `TERM` stays interactive, and a
/// pipe never becomes one.
#[test]
fn stderr_interactive_excludes_dumb_terminals_and_ci_pseudo_terminals() {
    // (is_terminal, TERM, CI, TF_BUILD, interactive)
    type Row = (
        bool,
        Option<&'static str>,
        Option<&'static str>,
        Option<&'static str>,
        bool,
    );
    let table: [Row; 14] = [
        (true, None, None, None, true),
        (true, Some("xterm-256color"), None, None, true),
        (true, Some("dumb"), None, None, false),
        (true, Some(" dumb "), None, None, false),
        (true, Some("dumb-emacs-ansi"), None, None, true),
        (true, Some("xterm"), Some("true"), None, false),
        (true, Some("xterm"), Some("1"), None, false),
        (true, Some("xterm"), Some("woodpecker"), None, false),
        (true, Some("xterm"), Some("false"), None, true),
        (true, Some("xterm"), Some("0"), None, true),
        (true, Some("xterm"), Some(""), None, true),
        (true, Some("xterm"), None, Some("True"), false),
        (false, Some("xterm"), None, None, false),
        (false, None, Some("false"), None, false),
    ];
    for (terminal, term, ci, tf_build, interactive) in table {
        assert_eq!(
            stderr_interactive_with(terminal, term, ci, tf_build),
            interactive,
            "terminal={terminal} TERM={term:?} CI={ci:?} TF_BUILD={tf_build:?}"
        );
    }
    // A CI pseudo-terminal now silences a machine format the way a pipe does.
    let ci_terminal = stderr_interactive_with(true, Some("xterm"), Some("true"), None);
    assert!(progress_silenced_with(false, None, None, true, ci_terminal));
    assert!(!progress_silenced_with(
        false,
        None,
        Some("1"),
        true,
        ci_terminal
    ));
}

/// Every production progress sink takes its terminal decision from
/// [`stderr_interactive`], so `TERM=dumb` and CI pseudo-terminals get plain
/// lines on every command, not only the one that was fixed.
#[test]
fn every_stderr_progress_sink_uses_the_shared_interactive_decision() {
    let sites = [
        ("cli/commands.rs", include_str!("../commands.rs")),
        (
            "cli/commands/check.rs",
            include_str!("../commands/check.rs"),
        ),
        (
            "cli/commands/context.rs",
            include_str!("../commands/context.rs"),
        ),
        (
            "cli/commands/explain.rs",
            include_str!("../commands/explain.rs"),
        ),
        (
            "cli/commands/pilot.rs",
            include_str!("../commands/pilot.rs"),
        ),
    ];
    let mut calls = 0;
    for (name, source) in sites {
        for (index, _) in source.match_indices("CliProgressSink::for_stderr(") {
            calls += 1;
            let tail = &source[index..];
            let args = tail.split(')').next().unwrap_or_default();
            assert!(
                args.contains("stderr_interactive("),
                "{name}: a progress sink must pass stderr_interactive(), not a raw terminal check: {args}"
            );
        }
    }
    assert_eq!(calls, 5, "expected the five production progress sinks");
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
        let sink = CliProgressSink::with_writer(Box::new(Buffer::new()), false, non_tty_policy());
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
        let sink = CliProgressSink::with_writer(Box::new(flagged.clone()), false, non_tty_policy());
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
        let sink = CliProgressSink::with_writer(Box::new(control.clone()), false, non_tty_policy());
        sink.hold_success_terminal();
        sink.emit(event(AnalysisProgressStage::BuildingOutput));
        sink.emit(event(AnalysisProgressStage::Completed));
    }
    assert!(control.text().contains("ripr progress: failed [diff]"));
}

#[test]
fn suppress_held_failure_drops_without_emitting_failed_line() {
    let suppressed = Buffer::new();
    {
        let sink =
            CliProgressSink::with_writer(Box::new(suppressed.clone()), false, non_tty_policy());
        sink.hold_success_terminal();
        sink.emit(event(AnalysisProgressStage::BuildingOutput));
        sink.emit(event(AnalysisProgressStage::Completed));
        sink.suppress_held_failure();
    }
    let text = suppressed.text();
    assert!(!text.contains("failed"), "#17037: got {text:?}");
    assert!(!text.contains("completed"), "#17037: got {text:?}");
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
    assert_eq!(
        stage_token(AnalysisProgressStage::PreparingWorkspace),
        "preparing_workspace"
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
    let sink = CliProgressSink::with_writer(Box::new(buffer.clone()), true, tty_immediate_policy());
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
    let sink = CliProgressSink::with_writer(Box::new(buffer.clone()), true, tty_immediate_policy());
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
fn shadowed_eprintln_finishes_the_open_tty_row_through_the_active_sink() {
    let buffer = Buffer::new();
    let sink = CliProgressSink::with_writer(Box::new(buffer.clone()), true, tty_immediate_policy());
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
}

/// Pins that a concurrent `for_stderr` install cannot steal the active stderr
/// owner between another test's install and its shadowed `eprintln!` (#16463).
#[test]
fn parallel_stderr_owner_install_blocks_until_drop() -> Result<(), String> {
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::sync::{Arc, Barrier};
    use std::thread;
    use std::time::Duration;

    let buffer = Buffer::new();
    let sink = CliProgressSink::with_writer(Box::new(buffer.clone()), true, tty_immediate_policy());
    sink.install_as_stderr_notice_owner();
    sink.emit(event(AnalysisProgressStage::Analyzing));

    let peer_started = Arc::new(AtomicBool::new(false));
    let peer_installed = Arc::new(AtomicBool::new(false));
    let barrier = Arc::new(Barrier::new(2));
    let peer = thread::spawn({
        let peer_started = Arc::clone(&peer_started);
        let peer_installed = Arc::clone(&peer_installed);
        let barrier = Arc::clone(&barrier);
        move || {
            peer_started.store(true, Ordering::Release);
            barrier.wait();
            let _other_owner = CliProgressSink::for_stderr(false, non_tty_policy());
            peer_installed.store(true, Ordering::Release);
        }
    });

    while !peer_started.load(Ordering::Acquire) {
        thread::yield_now();
    }
    barrier.wait();
    thread::sleep(Duration::from_millis(50));
    assert!(
        !peer_installed.load(Ordering::Acquire),
        "a second owner install must block while the first sink is active"
    );

    eprintln!("{LONG_UNAVAILABLE_NOTICE}");
    assert!(
        buffer.text().contains(LONG_UNAVAILABLE_NOTICE),
        "shadowed eprintln must stay on the active owner while a peer install is blocked: {:?}",
        buffer.text()
    );

    drop(sink);
    peer.join()
        .map_err(|err| format!("peer stderr-owner thread: {err:?}"))?;
    assert!(
        peer_installed.load(Ordering::Acquire),
        "peer install must finish after the first owner drops"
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
fn fast_human_pipe_holds_check_and_explain_progress() -> Result<(), Box<dyn std::error::Error>> {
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

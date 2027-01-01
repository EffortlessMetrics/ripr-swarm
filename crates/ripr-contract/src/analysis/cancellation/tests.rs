use super::*;
use std::sync::atomic::AtomicUsize;

#[cfg(unix)]
#[test]
fn producer_sigint_death_is_cancellation_once_the_cli_flag_arrives() -> Result<(), String> {
    let status = std::process::Command::new("sh")
        .args(["-c", "kill -INT $$"])
        .status()
        .map_err(|e| e.to_string())?;
    assert!(
        exited_by_sigint(&status),
        "fixture must die by SIGINT: {status:?}"
    );
    let flag = Arc::new(AtomicBool::new(false));
    let token = AnalysisCancellationToken::with_interrupt_flags(
        flag.clone(),
        Arc::new(AtomicBool::new(false)),
    );
    // The flag lands after the producer's exit is already observed.
    let late = std::thread::spawn({
        let flag = flag.clone();
        move || {
            std::thread::sleep(Duration::from_millis(50));
            flag.store(true, Ordering::SeqCst);
        }
    });
    let interrupted = with_token(&token, || cli_interrupted_after_exit(&status));
    late.join()
        .map_err(|_panic| "flag thread failed".to_string())?;
    assert!(
        interrupted,
        "SIGINT death with a late CLI flag is an interrupt"
    );

    // Negative: no flag ever arrives, so it stays a producer failure.
    let silent = AnalysisCancellationToken::with_interrupt_flags(
        Arc::new(AtomicBool::new(false)),
        Arc::new(AtomicBool::new(false)),
    );
    let failed = with_token(&silent, || {
        cli_interrupted_after_exit_within(&status, Duration::from_millis(20))
    });
    assert!(!failed, "an unannounced SIGINT death must stay a failure");
    // Negative: an ordinary token owns no flag to await.
    let ordinary = AnalysisCancellationToken::new();
    assert!(!with_token(&ordinary, || cli_interrupted_after_exit(
        &status
    )));
    Ok(())
}

#[cfg(unix)]
#[test]
fn producer_exit_reads_as_interrupt_only_from_a_raised_flag_or_awaited_sigint() -> Result<(), String>
{
    let run = |script: &str| {
        std::process::Command::new("sh")
            .args(["-c", script])
            .status()
            .map_err(|e| e.to_string())
    };
    let clean = run("exit 0")?;
    let failed = run("exit 1")?;
    let sigint = run("kill -INT $$")?;
    assert!(!exited_by_sigint(&clean), "fixture: {clean:?}");
    assert!(!exited_by_sigint(&failed), "fixture: {failed:?}");
    assert!(exited_by_sigint(&sigint), "fixture: {sigint:?}");
    let no_wait = Duration::from_millis(0);

    // A flag raised before the producer exits decides it, whatever the status.
    let raised = AnalysisCancellationToken::with_interrupt_flags(
        Arc::new(AtomicBool::new(true)),
        Arc::new(AtomicBool::new(false)),
    );
    for status in [&clean, &failed] {
        assert!(
            with_token(&raised, || cli_interrupted_after_exit_within(
                status, no_wait
            )),
            "{status:?}"
        );
    }

    // An ordinary failure under a flag that never rises is not an interrupt.
    let lowered = AnalysisCancellationToken::with_interrupt_flags(
        Arc::new(AtomicBool::new(false)),
        Arc::new(AtomicBool::new(false)),
    );
    assert!(!with_token(&lowered, || cli_interrupted_after_exit_within(
        &failed, no_wait
    )));

    // A SIGINT death with no captured token has no flag to read.
    assert!(!cli_interrupted_after_exit_within(&sigint, no_wait));
    Ok(())
}

#[cfg(unix)]
#[test]
fn cli_publication_hands_stdout_to_the_native_flag() -> Result<(), String> {
    let native = Arc::new(AtomicBool::new(false));
    let cli = AnalysisCancellationToken::with_interrupt_flags(
        Arc::new(AtomicBool::new(false)),
        native.clone(),
    );
    with_token(&cli, begin_cli_publication)?;
    assert!(native.load(Ordering::SeqCst));
    Ok(())
}

#[cfg(unix)]
#[test]
fn budget_token_keeps_caller_process_groups_and_reports_its_budget() {
    let started = Instant::now();
    let clock: AnalysisClock = Arc::new(move || started);
    let budgeted = AnalysisCancellationToken::with_budget(started, Duration::from_secs(1), clock);
    with_token(&budgeted, || assert!(!owns_process_groups()));
    assert_eq!(
        format!("{budgeted:?}"),
        "AnalysisCancellationToken { reason: None, has_budget: true }"
    );
    assert_eq!(
        format!("{:?}", AnalysisCancellationToken::new()),
        "AnalysisCancellationToken { reason: None, has_budget: false }"
    );
}

#[cfg(unix)]
#[test]
fn server_group_authority_follows_captured_token_only() -> Result<(), String> {
    assert!(!owns_process_groups());
    let flag = Arc::new(AtomicBool::new(false));
    let server = AnalysisCancellationToken::with_server_interrupt(flag.clone());
    let ordinary = AnalysisCancellationToken::new();
    let cli = AnalysisCancellationToken::with_interrupt_flags(
        Arc::new(AtomicBool::new(false)),
        Arc::new(AtomicBool::new(false)),
    );
    for token in [&ordinary, &cli] {
        with_token(token, || assert!(!owns_process_groups()));
    }
    let captured = with_token(&server, || {
        assert!(owns_process_groups());
        begin_cli_publication()?;
        assert!(!flag.load(Ordering::SeqCst));
        current_token().ok_or_else(|| "server context missing".to_string())
    })?;
    let worker = captured.for_check_budget_worker();
    std::thread::scope(|scope| {
        scope
            .spawn(|| {
                assert!(!owns_process_groups());
                with_optional_token(Some(&worker), || {
                    assert!(owns_process_groups());
                    flag.store(true, Ordering::SeqCst);
                    assert_eq!(
                        checkpoint_typed(),
                        Err(AnalysisCancellation {
                            kind: AnalysisAbortKind::Cancelled
                        }),
                    );
                });
                assert!(!owns_process_groups());
            })
            .join()
            .map_err(|_join| "captured server worker failed".to_string())
    })?;
    assert!(!owns_process_groups());
    Ok(())
}

#[test]
fn optional_worker_context_restores_after_unwind() -> Result<(), String> {
    let outer = AnalysisCancellationToken::new();
    outer.cancel(AnalysisAbortKind::Cancelled);
    let inner = AnalysisCancellationToken::new();
    let result = with_token(&outer, || {
        std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            with_optional_token(Some(&inner), || {
                assert_eq!(current_token(), Some(inner.clone()));
                std::panic::resume_unwind(Box::new("intentional context restoration control"));
            });
        }))
    });
    assert_eq!(
        result
            .err()
            .and_then(|payload| payload.downcast_ref::<&str>().copied()),
        Some("intentional context restoration control")
    );
    assert_eq!(current_token(), None);
    // Also verify restoration while the outer request is still installed.
    with_token(&outer, || {
        let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            with_optional_token(None, || std::panic::resume_unwind(Box::new(7usize)))
        }));
        assert_eq!(
            result
                .err()
                .and_then(|payload| payload.downcast_ref::<usize>().copied()),
            Some(7)
        );
        assert_eq!(
            checkpoint().err().as_deref(),
            Some("analysis cancelled: Cancelled")
        );
    });
    checkpoint()
}

#[test]
fn optional_worker_context_clears_and_restores_an_outer_request() -> Result<(), String> {
    let token = AnalysisCancellationToken::new();
    token.cancel(AnalysisAbortKind::Cancelled);
    with_token(&token, || {
        assert_eq!(current_token(), Some(token.clone()));
        with_optional_token(None, || {
            assert_eq!(current_token(), None);
            checkpoint()
        })?;
        assert_eq!(
            checkpoint().err().as_deref(),
            Some("analysis cancelled: Cancelled")
        );
        Ok::<(), String>(())
    })?;
    assert_eq!(current_token(), None);
    checkpoint()
}

#[test]
fn owned_budget_expires_and_default_token_has_no_deadline() -> Result<(), String> {
    let elapsed = Arc::new(AtomicUsize::new(0));
    let clock_elapsed = Arc::clone(&elapsed);
    let started = Instant::now();
    let clock: AnalysisClock = Arc::new(move || {
        started + Duration::from_millis(clock_elapsed.load(Ordering::SeqCst) as u64)
    });
    let token = AnalysisCancellationToken::with_budget(started, Duration::from_millis(10), clock);
    token.checkpoint().map_err(|error| error.to_string())?;
    elapsed.store(10, Ordering::SeqCst);
    if token.checkpoint().err().map(|error| error.kind) != Some(AnalysisAbortKind::DeadlineExceeded)
    {
        return Err("owned budget did not expire at equality".to_string());
    }
    let default = AnalysisCancellationToken::new();
    if default.remaining_budget().is_some() || default.abort_kind().is_some() {
        return Err("default LSP token acquired an automatic deadline".to_string());
    }
    default.checkpoint().map_err(|error| error.to_string())?;
    Ok(())
}

#[test]
fn expired_clock_preserves_first_reason_and_pure_error_query() -> Result<(), String> {
    let calls = Arc::new(AtomicUsize::new(0));
    let clock_calls = Arc::clone(&calls);
    let started = Instant::now();
    let token = AnalysisCancellationToken::with_budget(
        started,
        Duration::ZERO,
        Arc::new(move || {
            clock_calls.fetch_add(1, Ordering::SeqCst);
            started
        }),
    );
    if token.abort_kind().is_some() || calls.load(Ordering::SeqCst) != 0 {
        return Err("error classification advanced the deadline clock".to_string());
    }
    if !token.cancel(AnalysisAbortKind::Superseded)
        || token.checkpoint().err().map(|error| error.kind) != Some(AnalysisAbortKind::Superseded)
        || calls.load(Ordering::SeqCst) != 0
    {
        return Err("expired deadline replaced or polled an earlier cancellation".to_string());
    }
    Ok(())
}

#[test]
fn cancellation_is_visible_inside_scoped_context() -> Result<(), String> {
    let token = AnalysisCancellationToken::new();
    with_token(&token, checkpoint)?;
    if !token.cancel(AnalysisAbortKind::Superseded) {
        return Err("first cancellation should win".to_string());
    }
    let result = with_token(&token, checkpoint);
    if !result
        .as_ref()
        .is_err_and(|error| error.contains("Superseded"))
    {
        return Err(format!("expected superseded cancellation, got {result:?}"));
    }
    Ok(())
}

#[test]
fn nested_active_token_restores_cancelled_outer_context() -> Result<(), String> {
    let outer = AnalysisCancellationToken::new();
    let inner = AnalysisCancellationToken::new();
    if outer != outer.clone() || outer == inner {
        return Err("token identity must follow its owned shared state".to_string());
    }
    if !outer.cancel(AnalysisAbortKind::Superseded) {
        return Err("fixture could not cancel its outer token".to_string());
    }

    with_token(&outer, || {
        with_token(&inner, checkpoint)?;
        if !checkpoint().is_err_and(|error| error.contains("Superseded")) {
            return Err("nested token did not restore the cancelled outer context".to_string());
        }
        Ok(())
    })?;
    // The active token's constructor must remain deadline-free for LSP
    // callers, and an outer cancellation must not leak beyond its scope.
    inner.checkpoint().map_err(|error| error.to_string())?;
    checkpoint()?;
    Ok(())
}

#[test]
fn deadline_exceeded_is_reported_by_checkpoint() -> Result<(), String> {
    let token = AnalysisCancellationToken::new();
    if !token.cancel(AnalysisAbortKind::DeadlineExceeded) {
        return Err("deadline cancellation should win on an active token".to_string());
    }
    let result = with_token(&token, checkpoint);
    if !result
        .as_ref()
        .is_err_and(|error| error.contains("DeadlineExceeded"))
    {
        return Err(format!(
            "expected deadline-exceeded cancellation, got {result:?}"
        ));
    }
    Ok(())
}

#[test]
fn deadline_cancel_loses_to_an_earlier_superseded() -> Result<(), String> {
    let token = AnalysisCancellationToken::new();
    if !token.cancel(AnalysisAbortKind::Superseded) {
        return Err("first cancellation should win".to_string());
    }
    if token.cancel(AnalysisAbortKind::DeadlineExceeded) {
        return Err("deadline cancel must lose to an earlier superseded".to_string());
    }
    let result = with_token(&token, checkpoint);
    if !result
        .as_ref()
        .is_err_and(|error| error.contains("Superseded"))
    {
        return Err(format!(
            "expected the earlier superseded outcome to be preserved, got {result:?}"
        ));
    }
    Ok(())
}

#[test]
fn a_batch_propagates_its_first_ordinary_failure_over_any_abort() {
    // #6721: in either input order, an ordinary worker failure wins over a
    // sibling's abort, and the token then names the attempt as that
    // failure. A later checkpoint that hands the abort to work again makes
    // the abort the attempt's outcome once more.
    let failed = || WorkerError::Failed("failed to read src/a.rs".to_string());
    let aborted = || {
        WorkerError::Aborted(AnalysisCancellation {
            kind: AnalysisAbortKind::DeadlineExceeded,
        })
    };
    for errors in [vec![aborted(), failed()], vec![failed(), aborted()]] {
        let token = AnalysisCancellationToken::new();
        assert!(token.cancel(AnalysisAbortKind::DeadlineExceeded));
        assert!(token.checkpoint().is_err());
        assert_eq!(
            token.observed_abort(),
            Some(AnalysisAbortKind::DeadlineExceeded)
        );
        assert_eq!(
            select_batch_error(Some(&token), &errors),
            Some("failed to read src/a.rs".to_string())
        );
        assert_eq!(token.observed_abort(), None, "{errors:?}");
        assert!(token.checkpoint().is_err());
        assert_eq!(
            token.observed_abort(),
            Some(AnalysisAbortKind::DeadlineExceeded)
        );
    }

    // Two ordinary failures: the first in input order wins.
    let two = [
        WorkerError::Failed("first".to_string()),
        WorkerError::Failed("second".to_string()),
    ];
    assert_eq!(select_batch_error(None, &two), Some("first".to_string()));

    // Only aborts: the first abort's existing wording, still observed.
    let token = AnalysisCancellationToken::new();
    assert!(token.cancel(AnalysisAbortKind::Superseded));
    assert!(token.checkpoint().is_err());
    let aborts = [
        WorkerError::Aborted(AnalysisCancellation {
            kind: AnalysisAbortKind::Superseded,
        }),
        aborted(),
    ];
    assert_eq!(
        select_batch_error(Some(&token), &aborts),
        Some("analysis cancelled: Superseded".to_string())
    );
    assert_eq!(token.observed_abort(), Some(AnalysisAbortKind::Superseded));

    // No errors: nothing to propagate, and the token is untouched.
    let clean = AnalysisCancellationToken::new();
    assert_eq!(select_batch_error(Some(&clean), std::iter::empty()), None);
    assert_eq!(clean.observed_abort(), None);
}

#[test]
fn observed_abort_requires_a_checkpoint_to_hand_the_abort_to_work() {
    // #4860: a recorded reason alone does not name the attempt's outcome.
    let token = AnalysisCancellationToken::new();
    assert_eq!(token.observed_abort(), None);
    assert!(token.cancel(AnalysisAbortKind::Superseded));
    assert_eq!(token.abort_kind(), Some(AnalysisAbortKind::Superseded));
    assert_eq!(
        token.observed_abort(),
        None,
        "work that never reached a checkpoint was not stopped by the abort"
    );
    assert_eq!(
        token.checkpoint(),
        Err(AnalysisCancellation {
            kind: AnalysisAbortKind::Superseded
        })
    );
    assert_eq!(token.observed_abort(), Some(AnalysisAbortKind::Superseded));
    // First-cancel-wins: a later deadline cannot relabel the outcome.
    assert!(!token.cancel(AnalysisAbortKind::DeadlineExceeded));
    assert_eq!(token.observed_abort(), Some(AnalysisAbortKind::Superseded));
}

#[test]
fn budget_expiry_is_observed_as_the_deadline_kind_through_the_free_checkpoint() {
    let started = Instant::now();
    let token =
        AnalysisCancellationToken::with_budget(started, Duration::ZERO, Arc::new(move || started));
    assert_eq!(token.observed_abort(), None);
    let typed = with_token(&token, checkpoint_typed);
    assert_eq!(
        typed,
        Err(AnalysisCancellation {
            kind: AnalysisAbortKind::DeadlineExceeded
        })
    );
    assert_eq!(
        token.observed_abort(),
        Some(AnalysisAbortKind::DeadlineExceeded)
    );
    // The String checkpoint keeps the public wording.
    assert_eq!(
        with_token(&token, checkpoint).err().as_deref(),
        Some("analysis cancelled: DeadlineExceeded")
    );
}

fn fixed_clock(at: Instant) -> AnalysisClock {
    Arc::new(move || at)
}

#[test]
fn a_worker_error_keeps_its_own_wording() {
    assert_eq!(
        WorkerError::Aborted(AnalysisCancellation {
            kind: AnalysisAbortKind::Superseded
        })
        .into_message(),
        "analysis cancelled: Superseded"
    );
    assert_eq!(
        WorkerError::Failed("parse failed".to_string()).into_message(),
        "parse failed"
    );
}

#[test]
fn a_worker_error_displays_the_wording_it_hands_to_string_callers() {
    let aborted = || {
        WorkerError::Aborted(AnalysisCancellation {
            kind: AnalysisAbortKind::Cancelled,
        })
    };
    assert_eq!(aborted().to_string(), "analysis cancelled: Cancelled");
    assert_eq!(aborted().to_string(), aborted().into_message());
    let failed = || WorkerError::Failed("parse failed".to_string());
    assert_eq!(failed().to_string(), "parse failed");
    assert_eq!(failed().to_string(), failed().into_message());
    let boxed: Box<dyn std::error::Error + Send + Sync> = Box::new(failed());
    assert_eq!(boxed.to_string(), "parse failed");
}

#[test]
fn token_debug_shows_the_reason_and_whether_a_budget_exists() {
    let token = AnalysisCancellationToken::new();
    assert_eq!(
        format!("{token:?}"),
        "AnalysisCancellationToken { reason: None, has_budget: false }"
    );
    token.cancel(AnalysisAbortKind::Cancelled);
    let started = Instant::now();
    let budgeted = AnalysisCancellationToken::with_budget(
        started,
        Duration::from_secs(1),
        fixed_clock(started),
    );
    assert_eq!(
        format!("{token:?}"),
        "AnalysisCancellationToken { reason: Some(Cancelled), has_budget: false }"
    );
    assert_eq!(
        format!("{budgeted:?}"),
        "AnalysisCancellationToken { reason: None, has_budget: true }"
    );
}

#[test]
fn the_free_queries_read_only_the_installed_token() {
    assert_eq!(remaining_budget(), None);
    assert_eq!(current_abort_kind(), None);
    let started = Instant::now();
    let budgeted = AnalysisCancellationToken::with_budget(
        started,
        Duration::from_millis(500),
        fixed_clock(started + Duration::from_millis(200)),
    );
    assert_eq!(
        with_token(&budgeted, remaining_budget),
        Some(Duration::from_millis(300))
    );
    let superseded = AnalysisCancellationToken::new();
    superseded.cancel(AnalysisAbortKind::Superseded);
    assert_eq!(
        with_token(&superseded, current_abort_kind),
        Some(AnalysisAbortKind::Superseded)
    );
    assert_eq!(
        with_token(&AnalysisCancellationToken::new(), current_abort_kind),
        None
    );
}

#[test]
fn only_the_rendered_cancellation_prefix_reads_as_a_cancellation() {
    let rendered = AnalysisCancellation {
        kind: AnalysisAbortKind::DeadlineExceeded,
    }
    .to_string();
    assert!(is_cancellation_error(&rendered), "{rendered}");
    assert!(!is_cancellation_error(
        "wrapped: analysis cancelled: Cancelled"
    ));
    assert!(!is_cancellation_error("parse failed"));
}

#[cfg(unix)]
#[test]
fn the_cli_interrupt_flag_is_read_only_through_the_installed_token() {
    let flag = Arc::new(AtomicBool::new(false));
    let token = AnalysisCancellationToken::with_interrupt_flags(
        flag.clone(),
        Arc::new(AtomicBool::new(false)),
    );
    assert!(!cli_interrupted());
    assert!(!with_token(&token, cli_interrupted));
    flag.store(true, Ordering::SeqCst);
    assert!(with_token(&token, cli_interrupted));
    assert!(!cli_interrupted());
    assert!(!with_token(
        &AnalysisCancellationToken::new(),
        cli_interrupted
    ));
}

#[cfg(unix)]
#[test]
fn exit_130_counts_as_a_sigint_death_and_other_exits_do_not() {
    use std::os::unix::process::ExitStatusExt;
    // A normal exit's wait status carries the code in the high byte.
    let exit = |code: i32| std::process::ExitStatus::from_raw(code << 8);
    assert_eq!(exit(130).code(), Some(130), "fixture is a normal exit");
    assert!(exited_by_sigint(&exit(130)));
    assert!(!exited_by_sigint(&exit(0)));
    assert!(!exited_by_sigint(&exit(1)));
    assert!(!exited_by_sigint(&exit(2)));
}

#[cfg(unix)]
#[test]
fn publication_hands_off_to_native_interruption_and_reports_an_earlier_interrupt()
-> Result<(), String> {
    // No token: nothing to hand off.
    begin_cli_publication()?;

    let interrupted = Arc::new(AtomicBool::new(false));
    let native = Arc::new(AtomicBool::new(false));
    let token =
        AnalysisCancellationToken::with_interrupt_flags(interrupted.clone(), native.clone());
    with_token(&token, begin_cli_publication)?;
    assert!(native.load(Ordering::SeqCst));

    let interrupted = Arc::new(AtomicBool::new(true));
    let native = Arc::new(AtomicBool::new(false));
    let token = AnalysisCancellationToken::with_interrupt_flags(interrupted, native.clone());
    assert_eq!(
        with_token(&token, begin_cli_publication),
        Err("analysis cancelled: Cancelled".to_string())
    );
    assert!(native.load(Ordering::SeqCst));

    // A server token owns no native publication, so it hands off nothing.
    let server = AnalysisCancellationToken::with_server_interrupt(Arc::new(AtomicBool::new(true)));
    with_token(&server, begin_cli_publication)?;
    Ok(())
}

#[test]
fn a_sub_budget_stops_reserve_early_and_leaves_its_caller_running() -> Result<(), String> {
    let elapsed = Arc::new(AtomicUsize::new(0));
    let clock_elapsed = Arc::clone(&elapsed);
    let started = Instant::now();
    let clock: AnalysisClock = Arc::new(move || {
        started + Duration::from_millis(clock_elapsed.load(Ordering::SeqCst) as u64)
    });
    let caller = AnalysisCancellationToken::with_budget(started, Duration::from_millis(100), clock);
    elapsed.store(20, Ordering::SeqCst);
    let sub = caller
        .sub_budget(Duration::from_millis(30))
        .ok_or("a budgeted caller must give a sub-budget")?;
    if sub.remaining_budget() != Some(Duration::from_millis(50)) {
        return Err(format!(
            "sub-budget {:?}, not the 50 ms left after the reserve",
            sub.remaining_budget()
        ));
    }
    elapsed.store(69, Ordering::SeqCst);
    sub.checkpoint().map_err(|error| error.to_string())?;
    elapsed.store(70, Ordering::SeqCst);
    if sub.checkpoint().err().map(|error| error.kind) != Some(AnalysisAbortKind::DeadlineExceeded) {
        return Err("the sub-budget did not expire at the reserve".to_string());
    }
    if sub.observed_abort() != Some(AnalysisAbortKind::DeadlineExceeded) {
        return Err("the sub-budget expiry was not observed".to_string());
    }
    // The caller keeps the reserve: no abort recorded, checkpoint passes.
    caller.checkpoint().map_err(|error| error.to_string())?;
    if caller.abort_kind().is_some() || caller.observed_abort().is_some() {
        return Err("the sub-budget expiry leaked into the caller".to_string());
    }
    if AnalysisCancellationToken::new()
        .sub_budget(Duration::ZERO)
        .is_some()
    {
        return Err("a token without a budget must not give a sub-budget".to_string());
    }
    Ok(())
}

#[test]
fn a_caller_abort_stops_its_sub_budget_with_the_same_reason() -> Result<(), String> {
    let started = Instant::now();
    let caller = AnalysisCancellationToken::with_budget(
        started,
        Duration::from_mins(1),
        fixed_clock(started),
    );
    let sub = caller
        .sub_budget(Duration::from_secs(1))
        .ok_or("a budgeted caller must give a sub-budget")?;
    sub.checkpoint().map_err(|error| error.to_string())?;
    caller.cancel(AnalysisAbortKind::Superseded);
    if sub.checkpoint().err().map(|error| error.kind) != Some(AnalysisAbortKind::Superseded) {
        return Err("a superseded caller must stop its sub-budget as superseded".to_string());
    }
    // A sub-budget larger than what is left saturates at zero.
    let spent =
        AnalysisCancellationToken::with_budget(started, Duration::ZERO, fixed_clock(started));
    let none_left = spent
        .sub_budget(Duration::from_secs(1))
        .ok_or("a budgeted caller must give a sub-budget")?;
    if none_left.remaining_budget() != Some(Duration::ZERO) {
        return Err("a reserve past the caller's budget must leave zero".to_string());
    }
    Ok(())
}

#[test]
fn a_sub_budget_deadline_comes_from_one_clock_sample() -> Result<(), String> {
    // Every clock read advances 20 ms while `ticking`. Built at 20 ms into a
    // 100 ms caller with a 16 ms reserve, the sub-budget must end at 84 ms;
    // a second read to start it would push the end to 104 ms.
    let elapsed = Arc::new(AtomicUsize::new(0));
    let ticking = Arc::new(AtomicBool::new(false));
    let (clock_elapsed, clock_ticking) = (Arc::clone(&elapsed), Arc::clone(&ticking));
    let started = Instant::now();
    let clock: AnalysisClock = Arc::new(move || {
        let ms = if clock_ticking.load(Ordering::SeqCst) {
            clock_elapsed.fetch_add(20, Ordering::SeqCst) + 20
        } else {
            clock_elapsed.load(Ordering::SeqCst)
        };
        started + Duration::from_millis(ms as u64)
    });
    let caller = AnalysisCancellationToken::with_budget(started, Duration::from_millis(100), clock);
    ticking.store(true, Ordering::SeqCst);
    let sub = caller
        .sub_budget(Duration::from_millis(16))
        .ok_or("a budgeted caller must give a sub-budget")?;
    ticking.store(false, Ordering::SeqCst);
    elapsed.store(83, Ordering::SeqCst);
    sub.checkpoint().map_err(|error| error.to_string())?;
    elapsed.store(84, Ordering::SeqCst);
    if sub.checkpoint().err().map(|error| error.kind) != Some(AnalysisAbortKind::DeadlineExceeded) {
        return Err("the sub-budget outlived the caller deadline less its reserve".to_string());
    }
    caller.checkpoint().map_err(|error| error.to_string())
}

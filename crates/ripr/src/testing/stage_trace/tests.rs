use super::*;

#[test]
fn report_names_completed_stages_and_the_running_one() {
    let trace = StageTrace::default();
    assert_eq!(trace.report(), "no stage started");
    trace.enter("initialize");
    trace.enter("answer registrations");
    let report = trace.report();
    assert!(report.starts_with("initialize: "), "{report}");
    assert!(
        report.contains(" ms; answer registrations: still running after "),
        "{report}"
    );
}

#[test]
fn a_stalled_exchange_names_the_stage_that_used_the_budget() -> Result<(), String> {
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .map_err(|err| err.to_string())?;
    let trace = StageTrace::default();
    let inner = trace.clone();
    let result = runtime.block_on(trace.within(
        Duration::from_millis(50),
        "exchange timed out",
        async move {
            inner.enter("fast step");
            inner.enter("stalled step");
            std::future::pending::<()>().await;
            Ok(())
        },
    ));
    let Err(error) = result else {
        return Err("a pending exchange must time out".to_string());
    };
    assert!(
        error.starts_with("exchange timed out (budget 50 ms); stages: fast step: "),
        "{error}"
    );
    assert!(
        error.contains("stalled step: still running after "),
        "{error}"
    );
    Ok(())
}

#[test]
fn a_completed_exchange_returns_its_own_result() -> Result<(), String> {
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .map_err(|err| err.to_string())?;
    let trace = StageTrace::default();
    let result = runtime.block_on(trace.within(Duration::from_secs(5), "unused", async {
        Err::<(), String>("exchange error".to_string())
    }));
    assert_eq!(result, Err("exchange error".to_string()));
    Ok(())
}

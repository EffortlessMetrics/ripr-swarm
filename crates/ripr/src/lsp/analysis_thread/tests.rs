#![cfg(not(ripr_lib_test_skip = "lsp"))]
use super::{AnalysisThread, Job};
use std::sync::{Mutex, mpsc};

const ANALYSIS_THREAD_NAME: &str = "ripr-lsp-analysis";

fn runtime() -> Result<tokio::runtime::Runtime, String> {
    tokio::runtime::Builder::new_current_thread()
        .enable_time()
        .build()
        .map_err(|err| err.to_string())
}

#[test]
fn every_job_runs_on_the_same_thread() -> Result<(), String> {
    let worker = AnalysisThread::default();
    runtime()?.block_on(async {
        let first = worker.run(|| std::thread::current().id()).await?;
        let second = worker.run(|| std::thread::current().id()).await?;
        assert_eq!(first, second);
        assert_ne!(first, std::thread::current().id());
        Ok(())
    })
}

#[test]
fn a_panicking_job_fails_only_its_caller_and_the_thread_keeps_running() -> Result<(), String> {
    let worker = AnalysisThread::default();
    runtime()?.block_on(async {
        let before = worker.run(|| std::thread::current().id()).await?;
        // A runtime index failure stands in for an analysis bug; the index
        // is derived at runtime so the compiler cannot const-prove it.
        let out_of_bounds = std::env::args_os().count() + 1;
        let Err(err) = worker
            .run(move || {
                let slots = [0u8];
                slots[out_of_bounds]
            })
            .await
        else {
            return Err("a panicking job must report a failure".to_owned());
        };
        // Only the result channel closing produces this message; a failed
        // spawn or a thread that exits before taking the job reads
        // differently. The job also started, so it was not dropped
        // unrun: the panic is what closed the channel.
        assert!(
            err.starts_with("the analysis job ended without a result"),
            "{err}"
        );
        assert_eq!(worker.job_threads_for_test().len(), 2);
        let after = worker.run(|| std::thread::current().id()).await?;
        assert_eq!(before, after, "the thread survives the panic");
        Ok(())
    })
}

#[test]
fn a_job_queued_behind_a_panicking_job_still_runs() -> Result<(), String> {
    let worker = AnalysisThread::default();
    let out_of_bounds = std::env::args_os().count() + 1;
    runtime()?.block_on(async {
        // `join!` submits both jobs before either finishes: the second
        // waits in the channel while the first sleeps and then panics.
        let (failed, queued) = tokio::join!(
            worker.run(move || {
                std::thread::sleep(std::time::Duration::from_millis(100));
                let slots = [0u8];
                slots[out_of_bounds]
            }),
            worker.run(|| 7u8),
        );
        assert!(failed.is_err(), "the panicking job reports a failure");
        assert_eq!(queued?, 7);
        Ok(())
    })
}

#[test]
fn a_job_sent_after_the_thread_is_gone_starts_a_fresh_one() -> Result<(), String> {
    // A sender whose receiver is dropped fails every send, exactly as it
    // would after the analysis thread exited.
    let (dead, gone) = mpsc::channel::<Job>();
    drop(gone);
    let worker = AnalysisThread {
        sender: Mutex::new(Some(dead)),
        ..AnalysisThread::default()
    };
    runtime()?.block_on(async {
        let first = worker
            .run(|| {
                let current = std::thread::current();
                (current.id(), current.name().map(str::to_owned))
            })
            .await?;
        assert_eq!(first.1.as_deref(), Some(ANALYSIS_THREAD_NAME));
        // The fresh thread replaced the dead sender: the next job reuses
        // it instead of starting a third.
        let second = worker.run(|| std::thread::current().id()).await?;
        assert_eq!(first.0, second);
        assert_eq!(worker.job_threads_for_test().len(), 2);
        Ok(())
    })
}

/// #20780: the wait an exiting server makes ends when the running job ends,
/// covers a job still queued behind it, and gives up at its limit.
#[test]
fn waiting_for_idle_covers_running_and_queued_jobs_and_is_bounded() -> Result<(), String> {
    use std::time::Duration;
    let worker = AnalysisThread::default();
    assert!(
        worker.wait_until_idle(Duration::ZERO),
        "no job was accepted"
    );
    let (release, held) = mpsc::channel::<()>();
    let runtime = runtime()?;
    runtime.block_on(async {
        let mut running = Box::pin(worker.run(move || held.recv().is_ok()));
        let mut queued = Box::pin(worker.run(|| ()));
        // Poll each once: the job is submitted on the first poll, and dropping
        // the futures below leaves both jobs with nobody waiting, as `exit` does.
        let step = Duration::from_millis(1);
        assert!(
            tokio::time::timeout(step, running.as_mut()).await.is_err(),
            "the wait ended while a job was running"
        );
        assert!(
            tokio::time::timeout(step, queued.as_mut()).await.is_err(),
            "the wait ended while a job was queued"
        );
    });
    assert!(
        !worker.wait_until_idle(Duration::from_millis(50)),
        "a held job must not read as idle"
    );
    release.send(()).map_err(|err| err.to_string())?;
    assert!(worker.wait_until_idle(Duration::from_secs(30)));
    Ok(())
}

//! #12940: the review second stage stops on its own sub-budget and leaves the
//! caller running, while a caller abort or a consumer without a reserve still
//! ends the attempt.

use super::*;
use crate::analysis::cancellation::{
    AnalysisAbortKind, AnalysisCancellationToken, AnalysisClock, with_token,
};
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};

/// Observes every seam. `jump` (when set) moves the shared clock to `to_ms`
/// as soon as the consumer sees its first second-stage seam, and `abort`
/// cancels the caller there instead. A seam counts as second-stage by its
/// owner, not by `begin_second_stage`, which a consumer without a reserve
/// never receives.
struct Recorder {
    entries: Vec<String>,
    reserve: Option<Duration>,
    began: usize,
    stopped: Option<usize>,
    jump: Option<(Arc<AtomicU64>, u64)>,
    abort: Option<AnalysisCancellationToken>,
}

impl Recorder {
    fn new(reserve: Option<Duration>) -> Self {
        Self {
            entries: Vec::new(),
            reserve,
            began: 0,
            stopped: None,
            jump: None,
            abort: None,
        }
    }
}

impl ScopedEvidenceConsumer for Recorder {
    fn in_first_stage(&self, seam: &RepoSeam) -> bool {
        seam.owner().ends_with("eligible")
    }
    fn observe(&mut self, _: usize, entry: ClassifiedSeam) -> Result<(), String> {
        let second_stage = !self.in_first_stage(&entry.seam);
        self.entries.push(entry.seam.owner().to_string());
        if second_stage {
            if let Some((elapsed, to_ms)) = &self.jump {
                elapsed.store(*to_ms, Ordering::SeqCst);
            }
            if let Some(caller) = &self.abort {
                caller.cancel(AnalysisAbortKind::Cancelled);
            }
        }
        Ok(())
    }
    fn first_stage_sufficient(&self) -> bool {
        false
    }
    fn retained_payloads(&self) -> usize {
        self.entries.len()
    }
    fn second_stage_reserve(&self) -> Option<Duration> {
        self.reserve
    }
    fn begin_second_stage(&mut self) {
        self.began += 1;
    }
    fn second_stage_stopped(&mut self, pending: usize) {
        self.stopped = Some(pending);
    }
}

fn fixture() -> Result<(RustIndex, Vec<RepoSeam>, usize), String> {
    let path = PathBuf::from("src/lib.rs");
    let source = "pub fn eligible(n:i32)->bool { n >= 10 }\n\
                  pub fn other(n:i32)->bool { n < 20 }\n\
                  pub fn another(n:i32)->bool { n > 30 }\n";
    let index = index_from_files(&[
        (path.clone(), source),
        (
            PathBuf::from("tests/boundary.rs"),
            "#[test] fn exercises() { let _ = eligible(11); let _ = other(11); \
             let _ = another(31); }",
        ),
    ])?;
    let seams = inventory_seams_from_index(&[path], &index);
    let second = seams
        .iter()
        .filter(|seam| !seam.owner().ends_with("eligible"))
        .count();
    if second < 2 || second == seams.len() {
        return Err(format!(
            "fixture needs a first stage and two second-stage seams, got {second} of {}",
            seams.len()
        ));
    }
    Ok((index, seams, second))
}

/// A caller token with a 1000 ms budget read from `elapsed`.
fn caller(elapsed: &Arc<AtomicU64>) -> AnalysisCancellationToken {
    let started = Instant::now();
    let clock_elapsed = Arc::clone(elapsed);
    let clock: AnalysisClock =
        Arc::new(move || started + Duration::from_millis(clock_elapsed.load(Ordering::SeqCst)));
    AnalysisCancellationToken::with_budget(started, Duration::from_secs(1), clock)
}

#[test]
fn a_spent_sub_budget_stops_the_second_stage_and_leaves_the_caller_running() -> Result<(), String> {
    let (index, seams, second) = fixture()?;
    let first = seams.len() - second;
    let elapsed = Arc::new(AtomicU64::new(0));
    let token = caller(&elapsed);
    // The reserve is capped at a fifth of the 1000 ms left, so the second
    // stage has 800 ms; the first second-stage seam moves the clock to 950.
    let mut sink = Recorder::new(Some(Duration::from_secs(20)));
    sink.jump = Some((Arc::clone(&elapsed), 950));
    let (evaluated, skipped, _) = with_token(&token, || {
        classify_scoped_seams_streamed(&seams, &index, &mut sink, 1)
    })?;
    assert_eq!(sink.began, 1);
    assert_eq!(
        sink.stopped,
        Some(second - 1),
        "one second-stage window ran before the stop"
    );
    assert_eq!((evaluated, skipped), (first + 1, 0));
    assert!(token.abort_kind().is_none(), "the caller keeps its reserve");
    token.checkpoint().map_err(|error| error.to_string())?;

    // Control: the same consumer with time to spare evaluates everything.
    let spare = Arc::new(AtomicU64::new(0));
    let roomy = caller(&spare);
    let mut sink = Recorder::new(Some(Duration::from_secs(20)));
    let (evaluated, _, _) = with_token(&roomy, || {
        classify_scoped_seams_streamed(&seams, &index, &mut sink, 1)
    })?;
    assert_eq!(sink.stopped, None);
    assert_eq!(evaluated, seams.len());
    Ok(())
}

#[test]
fn without_a_reserve_or_a_budget_the_second_stage_cannot_stop_early() -> Result<(), String> {
    let (index, seams, _) = fixture()?;
    // No reserve: the caller's own deadline ends the attempt, as before.
    let elapsed = Arc::new(AtomicU64::new(0));
    let token = caller(&elapsed);
    let mut sink = Recorder::new(None);
    sink.jump = Some((Arc::clone(&elapsed), 1000));
    let result = with_token(&token, || {
        classify_scoped_seams_streamed(&seams, &index, &mut sink, 1)
    });
    assert_eq!(
        result.err().as_deref(),
        Some("analysis cancelled: DeadlineExceeded")
    );
    assert_eq!((sink.began, sink.stopped), (0, None));
    // A reserve under a token without a budget runs the stage to the end.
    let unbudgeted = AnalysisCancellationToken::new();
    let mut sink = Recorder::new(Some(Duration::from_secs(20)));
    let (evaluated, _, _) = with_token(&unbudgeted, || {
        classify_scoped_seams_streamed(&seams, &index, &mut sink, 1)
    })?;
    assert_eq!(
        (evaluated, sink.began, sink.stopped),
        (seams.len(), 0, None)
    );
    Ok(())
}

#[test]
fn a_caller_abort_during_the_second_stage_ends_the_attempt() -> Result<(), String> {
    let (index, seams, _) = fixture()?;
    let elapsed = Arc::new(AtomicU64::new(0));
    let token = caller(&elapsed);
    let mut sink = Recorder::new(Some(Duration::from_secs(20)));
    sink.abort = Some(token.clone());
    let result = with_token(&token, || {
        classify_scoped_seams_streamed(&seams, &index, &mut sink, 1)
    });
    assert_eq!(
        result.err().as_deref(),
        Some("analysis cancelled: Cancelled")
    );
    assert_eq!(sink.stopped, None, "an abort is not a budget stop");
    assert_eq!(token.observed_abort(), Some(AnalysisAbortKind::Cancelled));
    Ok(())
}

//! Bounded-noise growth measurements for complexity regression tests.
//!
//! Both sizes run the same number of repetitions. The batch grows until the
//! fastest small sample reaches 20 ms, so the 2 ms allowance is at most 10%
//! of that measurement. Samples are short and numerous (the minimum of 15
//! alternating pairs) rather than few and long: hosted runners showed the
//! larger size consistently 3.1-3.4x slower at 2x input (#11238). The cause
//! is not established; this design keeps each slice short so a sustained
//! slowdown within one long batch has less room to accumulate, and takes the
//! minimum over many alternating slices. An unresolved measurement fails instead of passing
//! below the floor. Interleaved samples reduce order effects; they cannot
//! eliminate asymmetric scheduling delays or establish a universal bound.
//! By default a retry retains the faster small baseline across batches, normalized for
//! equal repetitions: a small-only slowdown cannot erase a failed ratio.
//! This conservative baseline can reject a genuine cross-batch rate change.
//! The Python extraction guard uses the fastest-small pair from each batch.
//! If a retry passes only against its own small sample, its headroom must
//! cover the first pair's overrun as well. Each batch has the same number of
//! small and large repetitions, so their elapsed times can be added by size.
//! Nontermination is handled by the test runner, not by this assertion.

use std::time::{Duration, Instant};

const NOISE_ALLOWANCE: Duration = Duration::from_millis(2);
const MIN_SAMPLE: Duration = Duration::from_millis(20);
const RUNS: usize = 15;
const LONG_SLICE: Duration = Duration::from_millis(100);
const LONG_RUNS: usize = 3;
const MAX_REPETITIONS: usize = 65_536;

#[derive(Clone, Copy)]
pub(crate) enum Retry {
    Capped,
    Paired,
}

/// Compare work at two sizes, preserving the caller's semantic assertions on
/// every repetition. At 2x input, factor 3 separates linear from quadratic
/// growth; factor 6 permits quadratic work but rejects cubic growth once the
/// measured ratio exceeds the factor plus the bounded noise allowance.
pub(crate) fn assert_growth_within(
    label: &str,
    small: usize,
    large: usize,
    factor: u32,
    work: impl FnMut(usize),
) {
    Retry::Capped.assert_growth_within(label, small, large, factor, work);
}

impl Retry {
    pub(crate) fn assert_growth_within(
        self,
        label: &str,
        small: usize,
        large: usize,
        factor: u32,
        work: impl FnMut(usize),
    ) {
        let epoch = Instant::now();
        assert_growth_with_clock(self, label, small, large, factor, work, || epoch.elapsed());
    }
}

fn assert_growth_with_clock(
    retry: Retry,
    label: &str,
    small: usize,
    large: usize,
    factor: u32,
    mut work: impl FnMut(usize),
    mut now: impl FnMut() -> Duration,
) {
    assert_measured_growth(retry, label, small, large, factor, |size, repetitions| {
        let started = now();
        for _ in 0..repetitions {
            work(size);
        }
        now().saturating_sub(started)
    });
}

fn measure_batch(
    sampling: Retry,
    small: usize,
    large: usize,
    repetitions: usize,
    runs: usize,
    measure: &mut impl FnMut(usize, usize) -> Duration,
) -> (Duration, Duration) {
    let mut small_time = Duration::MAX;
    let mut large_time = Duration::MAX;
    let mut sample = 0;
    let mut effective_runs = runs;
    while sample < effective_runs {
        // Alternate order without dividing by independently calibrated
        // repetition counts: both samples must represent identical work.
        let (s, l) = if sample % 2 == 0 {
            (measure(small, repetitions), measure(large, repetitions))
        } else {
            let l = measure(large, repetitions);
            (measure(small, repetitions), l)
        };
        (small_time, large_time) = match sampling {
            Retry::Capped => (small_time.min(s), large_time.min(l)),
            // A slow small sample must not win because it makes the ratio look
            // better. On a tie use the faster of the two matched large samples.
            Retry::Paired => (small_time, large_time).min((s, l)),
        };
        // A first slice already far above the floor needs no more samples
        // than the original long-batch design took.
        if sample == 0 && s >= LONG_SLICE {
            effective_runs = LONG_RUNS;
        }
        sample += 1;
    }
    (small_time, large_time)
}

fn growth_limit(small_time: Duration, factor: u32) -> Duration {
    small_time * factor + NOISE_ALLOWANCE
}

fn assert_measured_growth(
    retry: Retry,
    label: &str,
    small: usize,
    large: usize,
    factor: u32,
    mut measure: impl FnMut(usize, usize) -> Duration,
) {
    assert!(small > 0 && large > small && factor > 0);
    let mut repetitions = 1;
    loop {
        let (small_time, large_time) =
            measure_batch(retry, small, large, repetitions, RUNS, &mut measure);
        if small_time >= MIN_SAMPLE {
            eprintln!(
                "{label}: {repetitions} repetitions, size {small} {small_time:?}, \
                 size {large} {large_time:?}, factor {factor}, allowance {NOISE_ALLOWANCE:?}"
            );
            let initial_limit = growth_limit(small_time, factor);
            if large_time <= initial_limit {
                return;
            }
            let retry_repetitions = repetitions * 2;
            eprintln!(
                "{label}: ratio check failed; remeasuring once at {retry_repetitions} repetitions"
            );
            let (small_retry, large_retry) =
                measure_batch(retry, small, large, retry_repetitions, RUNS, &mut measure);
            eprintln!(
                "{label}: remeasure size {small} {small_retry:?}, size {large} {large_retry:?}"
            );
            let retry_baseline = small_retry.min(small_time * 2);
            assert!(
                retry_baseline >= MIN_SAMPLE,
                "{label}: measurement unresolved: retry small sample {retry_baseline:?} \
                 remains below {MIN_SAMPLE:?}"
            );
            // Keep the capped pass. To recover only on the strength of a
            // slower small partner, the measured retry must also pay back the
            // first pair's miss. Each observed pair gets its original allowance.
            let first_overrun = large_time - initial_limit;
            let paired_recovery = matches!(retry, Retry::Paired)
                && large_retry + first_overrun <= growth_limit(small_retry, factor);
            assert!(
                large_retry <= growth_limit(retry_baseline, factor) || paired_recovery,
                "{label}: growth exceeded {factor}x plus {NOISE_ALLOWANCE:?} after remeasure: \
                 {retry_baseline:?} -> {large_retry:?} (measured retry small {small_retry:?}, \
                 first overrun {first_overrun:?})"
            );
            return;
        }
        assert!(
            repetitions < MAX_REPETITIONS,
            "{label}: measurement unresolved: small sample {small_time:?} remains below \
             {MIN_SAMPLE:?} after {repetitions} repetitions"
        );
        repetitions *= 2;
    }
}

#[cfg(test)]
mod tests;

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
//! A retry retains the faster small baseline across batches, normalized for
//! equal repetitions: a small-only slowdown cannot erase a failed ratio.
//! This conservative baseline can reject a genuine cross-batch rate change.
//! Nontermination is handled by the test runner, not by this assertion.

use std::time::{Duration, Instant};

const NOISE_ALLOWANCE: Duration = Duration::from_millis(2);
const MIN_SAMPLE: Duration = Duration::from_millis(20);
const RUNS: usize = 15;
const LONG_SLICE: Duration = Duration::from_millis(100);
const LONG_RUNS: usize = 3;
const MAX_REPETITIONS: usize = 65_536;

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
    let epoch = Instant::now();
    assert_growth_with_clock(label, small, large, factor, work, || epoch.elapsed());
}

fn assert_growth_with_clock(
    label: &str,
    small: usize,
    large: usize,
    factor: u32,
    mut work: impl FnMut(usize),
    mut now: impl FnMut() -> Duration,
) {
    assert_measured_growth(label, small, large, factor, |size, repetitions| {
        let started = now();
        for _ in 0..repetitions {
            work(size);
        }
        now().saturating_sub(started)
    });
}

fn measure_batch(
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
        small_time = small_time.min(s);
        large_time = large_time.min(l);
        // A first slice already far above the floor needs no more samples
        // than the original long-batch design took.
        if sample == 0 && s >= LONG_SLICE {
            effective_runs = LONG_RUNS;
        }
        sample += 1;
    }
    (small_time, large_time)
}

fn growth_within_factor(small_time: Duration, large_time: Duration, factor: u32) -> bool {
    large_time <= small_time * factor + NOISE_ALLOWANCE
}

fn assert_measured_growth(
    label: &str,
    small: usize,
    large: usize,
    factor: u32,
    mut measure: impl FnMut(usize, usize) -> Duration,
) {
    assert!(small > 0 && large > small && factor > 0);
    let mut repetitions = 1;
    loop {
        let (small_time, large_time) = measure_batch(small, large, repetitions, RUNS, &mut measure);
        if small_time >= MIN_SAMPLE {
            eprintln!(
                "{label}: {repetitions} repetitions, size {small} {small_time:?}, \
                 size {large} {large_time:?}, factor {factor}, allowance {NOISE_ALLOWANCE:?}"
            );
            if growth_within_factor(small_time, large_time, factor) {
                return;
            }
            let retry_repetitions = repetitions * 2;
            eprintln!(
                "{label}: ratio check failed; remeasuring once at {retry_repetitions} repetitions"
            );
            let (small_retry, large_retry) =
                measure_batch(small, large, retry_repetitions, RUNS, &mut measure);
            eprintln!(
                "{label}: remeasure size {small} {small_retry:?}, size {large} {large_retry:?}"
            );
            // Both retry batches double their work. A slower small batch must
            // not inflate the denominator and overturn an observed failure.
            // Retain the faster normalized baseline, just as measure_batch
            // retains its fastest sample, without changing factor or allowance.
            let retry_baseline = small_retry.min(small_time * 2);
            assert!(
                retry_baseline >= MIN_SAMPLE,
                "{label}: measurement unresolved: retry small sample {retry_baseline:?} \
                 remains below {MIN_SAMPLE:?}"
            );
            assert!(
                growth_within_factor(retry_baseline, large_retry, factor),
                "{label}: growth exceeded {factor}x plus {NOISE_ALLOWANCE:?} after remeasure: \
                 {retry_baseline:?} -> {large_retry:?} (measured retry small {small_retry:?})"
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

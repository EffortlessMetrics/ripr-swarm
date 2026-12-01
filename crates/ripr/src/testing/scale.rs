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
mod tests {
    use super::Retry::{Capped, Paired};
    use super::{assert_growth_with_clock, assert_growth_within};
    use std::cell::{Cell, RefCell};
    use std::time::Duration;

    fn assert_measured_growth(
        label: &str,
        small: usize,
        large: usize,
        factor: u32,
        measure: impl FnMut(usize, usize) -> Duration,
    ) {
        super::assert_measured_growth(Capped, label, small, large, factor, measure);
    }

    #[test]
    fn dispatcher_runs_both_sizes_with_the_same_calibrated_repetitions() {
        let elapsed = Cell::new(Duration::ZERO);
        let sizes = RefCell::new(Vec::new());
        assert_growth_with_clock(
            Capped,
            "dispatch",
            1,
            2,
            3,
            |size| {
                sizes.borrow_mut().push(size);
                elapsed.set(elapsed.get() + Duration::from_millis(2 * size as u64));
            },
            || elapsed.get(),
        );
        // The first qualifying small batch is 16 * 2 ms. Each size runs
        // fifteen samples at every doubling: 15 * (1+2+4+8+16) = 465.
        let sizes = sizes.into_inner();
        assert_eq!(sizes.iter().filter(|&&size| size == 1).count(), 465);
        assert_eq!(sizes.iter().filter(|&&size| size == 2).count(), 465);
        assert_eq!(sizes.len(), 930);
        assert_eq!(&sizes[..6], &[1, 2, 2, 1, 1, 2]);
    }

    #[test]
    fn matched_2x_linear_work_passes_even_below_the_initial_floor() {
        assert_measured_growth("linear", 1, 2, 3, |size, repetitions| {
            Duration::from_micros(2 * size as u64 * repetitions as u64)
        });
    }

    #[test]
    #[should_panic(expected = "quadratic: growth exceeded")]
    fn matched_2x_quadratic_work_fails_even_below_the_initial_floor() {
        assert_measured_growth("quadratic", 1, 2, 3, |size, repetitions| {
            Duration::from_micros(2 * (size * size * repetitions) as u64)
        });
    }

    #[test]
    fn quadratic_glob_growth_passes() {
        assert_measured_growth("quadratic glob", 1, 2, 6, |size, repetitions| {
            Duration::from_micros(2 * (size * size * repetitions) as u64)
        });
    }

    #[test]
    #[should_panic(expected = "cubic glob: growth exceeded")]
    fn cubic_glob_growth_fails() {
        assert_measured_growth("cubic glob", 1, 2, 6, |size, repetitions| {
            Duration::from_micros(2 * (size * size * size * repetitions) as u64)
        });
    }

    #[test]
    #[should_panic(expected = "measurement unresolved")]
    fn zero_measurements_cannot_pass() {
        assert_measured_growth("zero clock", 1, 2, 3, |_, _| Duration::ZERO);
    }

    #[test]
    #[should_panic(expected = "measurement unresolved")]
    fn positive_measurements_stuck_below_floor_cannot_pass() {
        assert_measured_growth("unresolved clock", 1, 2, 3, |_, _| {
            Duration::from_millis(19)
        });
    }

    #[test]
    #[should_panic(expected = "stalled quadratic: growth exceeded")]
    fn one_stalled_small_sample_cannot_satisfy_calibration() {
        let mut first = true;
        assert_measured_growth("stalled quadratic", 1, 2, 3, |size, repetitions| {
            if first {
                first = false;
                Duration::from_secs(1)
            } else {
                Duration::from_micros(2 * (size * size * repetitions) as u64)
            }
        });
    }

    #[test]
    fn one_stalled_large_sample_is_remeasured_before_failing() {
        for interleave in [false, true] {
            let mut samples = Vec::new();
            let mut large_samples = 0;
            assert_measured_growth("stalled large remeasure", 1, 2, 3, |size, repetitions| {
                if interleave {
                    // Deterministically exercise another measurement between
                    // samples. A shared phase flag let it restart this stall.
                    assert_measured_growth("interleaved linear", 1, 2, 3, |size, repetitions| {
                        Duration::from_millis(20 * size as u64 * repetitions as u64)
                    });
                }
                samples.push((size, repetitions));
                let base = Duration::from_millis(20 * size as u64 * repetitions as u64);
                if size == 2 {
                    large_samples += 1;
                    // Stall the entire initial batch so its minimum fails,
                    // then recover independently of the implementation's phase.
                    if large_samples <= 15 {
                        return base * 4;
                    }
                }
                base
            });
            // A silent success without retrying, or a retry without doubling
            // both sizes, must not satisfy this control.
            assert_eq!(samples.len(), 60);
            for sample in [(1, 1), (2, 1), (1, 2), (2, 2)] {
                assert_eq!(samples.iter().filter(|&&seen| seen == sample).count(), 15);
            }
        }
    }

    #[test]
    fn isolated_large_stall_does_not_reject_linear_work() {
        let mut stalled = false;
        assert_measured_growth("linear stall", 1, 2, 3, |size, repetitions| {
            if size == 2 && !stalled {
                stalled = true;
                Duration::from_secs(10)
            } else {
                Duration::from_millis(100 * (size * repetitions) as u64)
            }
        });
    }

    #[test]
    fn allowance_boundary_is_inclusive() {
        assert_measured_growth("boundary", 1, 2, 3, |size, _| {
            Duration::from_millis(if size == 1 { 20 } else { 62 })
        });
    }

    #[test]
    #[should_panic(expected = "over boundary: growth exceeded")]
    fn measurement_just_outside_allowance_fails() {
        assert_measured_growth("over boundary", 1, 2, 3, |size, _| {
            Duration::from_micros(if size == 1 { 20_000 } else { 62_001 })
        });
    }

    #[test]
    fn inflated_retry_small_samples_cannot_hide_observed_quadratic_growth() -> Result<(), String> {
        for retry in [Capped, Paired] {
            check_inflated_retry(retry)?;
        }
        Ok(())
    }

    fn check_inflated_retry(retry: super::Retry) -> Result<(), String> {
        let mut initial_pairs = 0;
        let mut retry_small = 0;
        let mut retry_large = 0;
        let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            super::assert_measured_growth(
                retry,
                "inflated retry",
                1_000,
                2_000,
                3,
                |size, repetitions| {
                    assert!(repetitions <= 32);
                    if repetitions == 32 {
                        if size == 1_000 {
                            retry_small += 1;
                            Duration::from_nanos(101_406_267)
                        } else {
                            retry_large += 1;
                            Duration::from_nanos(297_208_640)
                        }
                    } else {
                        if repetitions == 16 && size == 1_000 {
                            initial_pairs += 1;
                        }
                        let nanos = if size == 1_000 {
                            32_640_922
                        } else {
                            135_825_710
                        };
                        Duration::from_nanos(nanos * repetitions as u64 / 16)
                    }
                },
            );
        }));
        assert_eq!(initial_pairs, 15);
        assert!(retry_small >= 3);
        assert_eq!(retry_small, retry_large);
        let failure = match result {
            Ok(()) => return Err("the observed quadratic trace must not pass".to_owned()),
            Err(failure) => failure,
        };
        let message = failure
            .downcast_ref::<String>()
            .map(String::as_str)
            .or_else(|| failure.downcast_ref::<&str>().copied())
            .unwrap_or("");
        assert!(
            message.contains("inflated retry: growth exceeded"),
            "{message}"
        );
        Ok(())
    }

    #[test]
    #[should_panic(expected = "faster retry: growth exceeded")]
    fn faster_retry_small_sample_remains_the_baseline() {
        assert_measured_growth("faster retry", 1, 2, 3, |size, repetitions| {
            assert!(matches!(size, 1 | 2) && matches!(repetitions, 1 | 2));
            let millis = if repetitions == 1 {
                if size == 1 { 20 } else { 80 }
            } else if size == 1 {
                30
            } else {
                100
            };
            Duration::from_millis(millis)
        });
    }

    #[test]
    #[should_panic(expected = "measurement unresolved")]
    fn retry_small_sample_below_floor_cannot_pass() {
        assert_measured_growth("retry floor", 1, 2, 3, |size, repetitions| {
            assert!(matches!(size, 1 | 2) && matches!(repetitions, 1 | 2));
            let millis = if repetitions == 1 {
                if size == 1 { 20 } else { 80 }
            } else {
                size as u64
            };
            Duration::from_millis(millis)
        });
    }

    #[test]
    fn python_extraction_accepts_the_paired_darwin_retry() {
        // #15483, run 46235940730/job 141270412047 logged batch minima.
        // Replay those durations as identical pairs; the log does not retain
        // individual samples. Both sizes must run three times in each batch.
        let mut samples = Vec::new();
        super::assert_measured_growth(
            Paired,
            "python extraction",
            2_500,
            5_000,
            3,
            |size, repetitions| {
                samples.push((size, repetitions));
                assert!(matches!(size, 2_500 | 5_000));
                let (small, large) = [
                    (1_151_810_583, 3_458_181_959),
                    (2_515_582_333, 7_292_448_584),
                ][repetitions - 1];
                Duration::from_nanos(if size == 2_500 { small } else { large })
            },
        );
        for repetitions in [1, 2] {
            for size in [2_500, 5_000] {
                assert_eq!(
                    samples
                        .iter()
                        .filter(|&&s| s == (size, repetitions))
                        .count(),
                    3
                );
            }
        }
    }

    #[test]
    #[should_panic(expected = "mismatched retry: growth exceeded")]
    fn paired_retry_keeps_the_large_partner_of_the_fastest_small_sample() {
        let mut retry_calls = 0;
        super::assert_measured_growth(Paired, "mismatched retry", 1, 2, 3, |size, repetitions| {
            if repetitions == 1 {
                return Duration::from_millis(if size == 1 { 100 } else { 400 });
            }
            assert_eq!(repetitions, 2);
            // Interleaved pairs (200, 800), (500, 550), (500, 550).
            // Independent minima would manufacture a passing (200, 550).
            let millis = [200, 800, 550, 500, 500, 550][retry_calls];
            retry_calls += 1;
            Duration::from_millis(millis)
        });
    }

    #[test]
    #[should_panic(expected = "paired quadratic: growth exceeded")]
    fn paired_retry_rejects_real_quadratic_work() {
        Paired.assert_growth_within("paired quadratic", 1_000, 2_000, 3, |n| spin(n * n / 4));
    }

    fn spin(units: usize) {
        let mut acc = 0usize;
        for i in 0..units {
            acc = std::hint::black_box(acc.wrapping_add(i));
        }
        std::hint::black_box(acc);
    }

    #[test]
    #[should_panic(expected = "quadratic stand-in: growth exceeded")]
    fn real_clock_rejects_quadratic_work_at_the_guard_sizes() {
        // Deliberately quadratic work through the real wall clock: doubling
        // the size quadruples the cost, so the 3x guard must still fail.
        assert_growth_within("quadratic stand-in", 1_000, 2_000, 3, |n| spin(n * n / 4));
    }
}

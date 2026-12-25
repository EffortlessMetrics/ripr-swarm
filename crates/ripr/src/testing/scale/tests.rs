#![cfg(not(ripr_lib_test_skip = "testing"))]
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
#[should_panic(expected = "fast cubic: growth exceeded")]
fn cubic_work_fails_when_the_large_batch_runs_40_percent_too_fast() {
    // The margin of the real-clock control below: 8x growth, measured at 60%.
    assert_measured_growth("fast cubic", 1, 2, 3, |size, repetitions| {
        let percent = if size == 2 { 60 } else { 100 };
        Duration::from_micros(2 * (size.pow(3) * repetitions * percent / 100) as u64)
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
#[should_panic(expected = "cubic stand-in: growth exceeded")]
fn real_clock_rejects_superlinear_work_at_the_guard_sizes() {
    // Real work through the real wall clock. Doubling the size makes this
    // cost 8 times as much, so the 3x guard still fails when a loaded runner
    // measures the large batch 40% too fast. Quadratic work (4x) left room
    // for only 25% and passed twice on hosted runners (#15100, #21314). The
    // fake-clock tests above pin how the guard judges exact ratios.
    assert_growth_within("cubic stand-in", 1_000, 2_000, 3, |n| {
        spin(n * n / 1_000 * n / 4);
    });
}

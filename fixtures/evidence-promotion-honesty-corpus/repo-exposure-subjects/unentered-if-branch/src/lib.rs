//! #18636: a seam inside an `if` block no related test input enters.
//! `small_rate_is_kept` passes `0.2`, which leaves `rate > 0.5` false, so the
//! `0.6` return never runs under it: a mutant `0.6 -> 0.0` survives. The
//! `else` block it does enter stays strongly gripped. `tier` is the control:
//! its test enters the guarded block.

pub fn discount(rate: f64) -> f64 {
    if rate > 0.5 {
        0.6
    } else {
        rate
    }
}

pub fn tier(amount: u32) -> u32 {
    if amount >= 10 {
        return 3;
    }
    1
}

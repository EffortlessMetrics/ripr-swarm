//! #18657: a seam after an early return every related test input takes.
//! `large_amount_is_tier_three` passes `12`, which makes `amount >= 10`
//! true, so the tail `7` never runs under it: a mutant `7 -> 0` survives.
//! The `return 3` it does reach stays strongly gripped. `level` is the
//! control: one of its tests falls through to the tail.

pub fn tier(amount: u32) -> u32 {
    if amount >= 10 {
        return 3;
    }
    7
}

pub fn level(amount: u32) -> u32 {
    if amount >= 10 {
        return 3;
    }
    7
}

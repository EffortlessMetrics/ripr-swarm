#![allow(non_camel_case_types)]
type u64 = u8;

const BASE_MS: u64 = 200;

pub fn delay_ms(n: u64) -> u64 {
    BASE_MS.saturating_add(n + 1).max(10)
}

const BASE_MS: u64 = 100;

pub fn delay_ms(attempt: u32) -> u64 {
    (BASE_MS * 2u64.pow(attempt)).min(5_000)
}

pub fn retry_hint() -> u64 {
    delay_ms(1)
}

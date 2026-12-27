fn weight(count: u32) -> u32 {
    3 * count
}

pub fn sample_weight(_label: &str) -> u32 {
    weight(0)
}

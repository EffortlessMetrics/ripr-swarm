pub fn base_rate(level: u32) -> f64 {
    let _ = level;
    100.5
}

pub fn tier_rate(level: u32) -> f64 {
    match level {
        0 => 100.5,
        _ => 1.0,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn base_rate_is_pinned() {
        assert_eq!(base_rate(0), 7.25);
    }

    #[test]
    fn tier_rate_is_pinned() {
        assert_eq!(tier_rate(0), 100.25);
    }
}

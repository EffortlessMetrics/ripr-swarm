pub fn scaled(a: u64) -> u64 {
    let Some(x) = a.checked_mul(3) else {
        return u64::MAX - 1;
    };
    x.saturating_add(u64::MAX)
}

fn clipped(a: u64) -> u64 {
    if a > 10 {
        return u64::MAX - 1;
    }
    u64::MAX
}

pub fn clip(a: u64) -> u64 {
    clipped(a)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn scaled_saturates() {
        assert_eq!(scaled(2), u64::MAX);
    }

    #[test]
    fn clip_at_two() {
        assert_eq!(clip(2), u64::MAX);
    }
}

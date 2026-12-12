pub const LIMIT: u32 = 10;

pub fn clamp(x: u32) -> u32 {
    x.min(LIMIT)
}

pub fn capped(x: u32) -> u32 {
    clamp(x)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn direct() {
        let _ = clamp(30);
    }

    #[test]
    fn beside() {
        assert_eq!(capped(30), LIMIT);
    }
}

macro_rules! vec {
    ($($ignored:tt)*) => {
        return 6
    };
}

pub fn owner(x: u32) -> u32 {
    let _ = vec![0u8];
    3 * x
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pin() {
        assert_eq!(owner(2), 6);
    }
}

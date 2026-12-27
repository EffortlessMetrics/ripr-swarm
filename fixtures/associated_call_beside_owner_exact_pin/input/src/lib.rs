pub struct Size(pub u64);

impl Size {
    pub fn kb(n: u64) -> u64 {
        n * 1024
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn two_kb_is_2048() {
        assert_eq!(Size::kb(2), 2048);
    }
}

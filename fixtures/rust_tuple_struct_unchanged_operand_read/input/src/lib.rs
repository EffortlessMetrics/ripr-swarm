#[derive(Debug, PartialEq)]
pub struct Size(pub u64, pub u64);

impl Size {
    pub fn kb(n: u64) -> Size {
        Size(n * 1024, n + 1)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn kb_bytes() {
        assert_eq!(Size::kb(2).0, 2048);
    }
}

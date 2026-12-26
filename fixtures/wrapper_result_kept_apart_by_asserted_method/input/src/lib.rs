pub fn discount(price: u32) -> u32 {
    if price >= 100 { price - 10 } else { price }
}

pub fn checkout(price: u32) -> u32 {
    discount(price)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pays() {
        assert_eq!(checkout(100).min(95), 90);
    }
}

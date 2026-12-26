pub async fn over(qty: u32) -> bool {
    qty >= 10
}

#[cfg(test)]
mod tests {
    use super::*;

    async fn check(qty: u32, expected: bool) {
        assert_eq!(over(qty).await, expected);
    }

    #[tokio::test]
    async fn at_the_boundary() {
        check(10, false).await;
    }
}

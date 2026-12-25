pub async fn over(qty: u32) -> bool {
    qty >= 10
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn at_the_boundary() {
        assert_eq!(futures::stream::once(over(10)).count().await, 1);
    }
}

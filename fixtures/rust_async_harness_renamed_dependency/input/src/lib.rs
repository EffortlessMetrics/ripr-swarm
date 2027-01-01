pub async fn fetch_limit(capacity: i32, threshold: i32) -> i32 {
    if capacity > threshold { capacity - 10 } else { capacity }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn at_threshold_is_unchanged() {
        let result = fetch_limit(50, 50).await;
        assert_eq!(result, 50);
    }
}

pub fn similarity(a: &str, b: &str) -> f64 {
    if a.is_empty() && b.is_empty() {
        return 0.0;
    }
    1.0 - (distance(a, b) as f64) / (a.len().max(b.len()) as f64)
}

pub fn distance(a: &str, b: &str) -> usize {
    a.len().max(b.len())
}

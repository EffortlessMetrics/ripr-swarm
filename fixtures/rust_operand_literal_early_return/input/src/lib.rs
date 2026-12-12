pub fn dist(a: &str, b: &str) -> usize {
    a.len().abs_diff(b.len())
}

pub fn similarity(a: &str, b: &str) -> usize {
    let len = a.len().max(b.len());
    if len == 0 {
        return 100;
    }
    100 - dist(a, b) * 90 / len
}

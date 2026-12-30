pub fn ratio(n: u32, d: u32) -> f64 {
    if d == 0 {
        return 0.0;
    }
    n as f64 / d as f64
}

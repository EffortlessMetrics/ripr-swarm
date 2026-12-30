pub fn n_big(v: &[u32]) -> usize {
    v.iter().filter(|x| **x >= 18).count()
}

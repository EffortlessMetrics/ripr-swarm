pub fn carry_hint(a: (usize, Option<usize>), b: (usize, Option<usize>)) -> Option<usize> {
    match (a.1, b.1) {
        (Some(x), Some(y)) => Some(x * y),
        (Some(0), None) | (None, Some(0)) => Some(1),
        _ => None,
    }
}

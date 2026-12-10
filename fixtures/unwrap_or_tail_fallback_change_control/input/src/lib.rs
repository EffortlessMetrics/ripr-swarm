pub fn from_usize(n: usize) -> Option<usize> {
    if n <= 5 { Some(n) } else { None }
}

pub fn increment(current: usize) -> usize {
    from_usize(current + 1).unwrap_or(current + 1)
}

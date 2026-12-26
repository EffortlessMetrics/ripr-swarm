pub fn level(n: usize) -> Option<usize> {
    if n <= 5 { Some(n) } else { None }
}

pub fn to_level(n: usize) -> Option<usize> {
    level(n.min(4))
}

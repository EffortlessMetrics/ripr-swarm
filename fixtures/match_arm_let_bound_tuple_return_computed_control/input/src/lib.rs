pub fn split_hint(carry: Option<u32>) -> (u32, Option<u32>) {
    let hi = match carry {
        None => Some(2),
        Some(v) => Some(v + 1),
    };
    (u32::from(hi.is_some()), hi.map(|v| v.min(1)))
}

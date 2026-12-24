pub fn bump(n: i32) -> Option<i32> {
    if n > 100 {
        return None;
    }
    Some(n * 3)
}

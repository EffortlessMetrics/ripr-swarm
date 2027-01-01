pub fn discount(amount: u32, threshold: u32) -> Option<u32> {
    if amount > threshold { Some(amount / 10) } else { None }
}

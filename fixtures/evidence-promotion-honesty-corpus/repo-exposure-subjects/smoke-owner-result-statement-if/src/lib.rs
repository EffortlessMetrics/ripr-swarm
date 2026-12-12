pub fn discount(amount: u32, threshold: u32) -> Option<u32> {
    let mut flag = false;
    if amount > threshold {
        flag = true;
    }
    let _ = flag;
    Some(amount / 10)
}

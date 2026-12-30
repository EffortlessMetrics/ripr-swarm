use std::time::Duration;

pub fn padded(left: Duration) -> u128 {
    left.as_millis() + 2
}

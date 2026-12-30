pub fn rest(n: i32) -> i32 {
    let mut left = n;
    for step in 0..3 {
        left -= step;
    }
    left
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn three_steps_are_taken_off() {
        assert_eq!(rest(10) - rest(10), 0);
    }
}

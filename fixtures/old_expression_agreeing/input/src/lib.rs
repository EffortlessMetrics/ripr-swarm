fn helper(n: i32) -> i32 {
    n * 2 + 4
}

pub fn total(n: i32) -> i32 {
    n * 3
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn four() {
        assert_eq!(total(4), 12);
    }
}

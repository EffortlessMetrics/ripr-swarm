use std::cmp::Ordering;

pub fn cmp_pre(left: &str, right: &str) -> Ordering {
    match (left.is_empty(), right.is_empty()) {
        (true, true) => return Ordering::Equal,
        #[cfg(any())]
        (true, false) => return Ordering::Less,
        (true, false) => return Ordering::Greater,
        (false, _) => {}
    }
    left.cmp(right)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn empty_left_sorts_after() {
        assert_eq!(cmp_pre("", "rc.1"), Ordering::Greater);
    }
}

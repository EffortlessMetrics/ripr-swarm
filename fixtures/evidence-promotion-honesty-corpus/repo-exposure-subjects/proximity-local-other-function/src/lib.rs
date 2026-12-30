#[derive(Debug, PartialEq)]
pub enum Reduction {
    Failure,
    Over(u64),
}

pub fn reduce(tokens: u64) -> Reduction {
    if tokens > 9 { Reduction::Failure } else { Reduction::Over(tokens) }
}

/// The assertion in `reduce_over` reads the result of `reduce` through a local.
pub fn consume(tokens: u64) -> bool {
    match reduce(tokens) {
        Reduction::Failure => false,
        Reduction::Over(wait) => wait < 5,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn consume_runs() {
        let _ = consume(1);
    }

    #[test]
    fn reduce_over() {
        let r = reduce(3);
        assert_eq!(r, Reduction::Over(3));
    }
}

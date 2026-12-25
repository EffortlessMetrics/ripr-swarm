#[derive(Clone, Debug, PartialEq)]
pub struct Batch {
    pub size: u32,
    pub full: bool,
}

pub fn batch(items: u32) -> Batch {
    let limit = items
        .saturating_add(5)
        .min(9000);
    if items > limit {
        return Batch {
            size: 0,
            full: true,
        };
    }
    Batch {
        size: limit,
        full: false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_limit_is_returned() {
        assert_eq!(
            batch(3),
            Batch {
                size: 8,
                full: false,
            }
        );
    }
}

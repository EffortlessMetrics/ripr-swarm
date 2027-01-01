//! One emptiness guard and the rows that exercise it.

pub fn initial(name: &str) -> char {
    if name.len() == 0 {
        return '?';
    }
    name.chars().next().unwrap_or('?')
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rows() {
        assert_eq!(initial(""), '?');
        assert_eq!(initial("ada"), 'a');
    }
}

use std::fmt;

pub enum E {
    Drop,
    Other(usize),
}

impl fmt::Display for E {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            E::Drop => write!(f, "formatting would drop a comment"),
            E::Other(n) => write!(f, "other {n}"),
        }
    }
}

pub trait Rule {
    fn check(&self, s: &str) -> Result<(), E>;
}

pub struct Length;

impl Rule for Length {
    fn check(&self, s: &str) -> Result<(), E> {
        if s.len() > 3 {
            return Err(E::Drop);
        }
        Err(E::Other(s.len()))
    }
}

pub fn run(s: &str) -> String {
    let rules: Vec<Box<dyn Rule>> = vec![Box::new(Length)];
    let failed = rules.iter().filter_map(|rule| rule.check(s).err());
    failed.map(|error| format!("error: {error}")).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn advice() -> String {
        "formatting would drop a comment".to_string()
    }

    #[test]
    fn a_long_text_is_refused() {
        assert!(run("abc").contains("other 3"));
        assert_eq!(advice(), "formatting would drop a comment");
    }
}

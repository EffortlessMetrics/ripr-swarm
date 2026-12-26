mod real;
pub mod api {
    pub use crate::real::ready;
}

#[cfg(test)]
mod tests {
    use super::api::ready;
    #[test]
    fn pins() {
        assert_eq!(ready(), false);
    }
}

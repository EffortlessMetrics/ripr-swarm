pub fn label(value: &str) -> String {
    let text = value.trim();
    if text.len() < 3 {
        return "short".to_string();
    }
    text.to_uppercase()
}

#[cfg(test)]
mod tests {
    use super::label;

    #[test]
    fn labels_the_text() {
        assert_eq!(label(" abc "), "short");
    }
}

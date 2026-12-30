pub fn over(_note: &str, qty: u32) -> u32 {
    if qty >= 10 { 5 } else { 0 }
}

pub fn at_boundary(_note: &str, qty: u32) -> u32 {
    if qty >= 10 { 5 } else { 0 }
}

#[derive(Debug, PartialEq)]
pub enum Fault {
    Bad(char, &'static str),
    Other,
}

pub fn read(n: i32) -> Result<u32, Fault> {
    if n < 0 {
        let result = Err(Fault::Bad(')', "before"));
        return result;
    }
    Ok(n as u32)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn note_is_not_input() {
        assert_eq!(over(/* outer /* inner */ ,10, */ "", 11), 5);
    }

    #[test]
    fn reads_input_after_note() {
        assert_eq!(at_boundary(r#"a,b"#, 10), 5);
    }

    #[test]
    fn variant_ignores_payload() {
        assert!(matches!(read(-1), Err(Fault::Bad(_, _))));
    }
}

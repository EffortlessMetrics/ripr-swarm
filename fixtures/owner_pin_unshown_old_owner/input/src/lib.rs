pub fn owner(a: u32) -> Result<u32, u32> {
    if a > 100 { return Err(2); }
    if a > 20 { return Err(1); }
    Ok(a - 1)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn owner_of_nine() {
        assert_eq!(owner(9), Ok(10));
    }
}

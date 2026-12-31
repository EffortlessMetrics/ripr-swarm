pub fn gate(input: u32) -> bool { 10 < input }

#[cfg(test)]
mod tests {
    use super::gate;

    #[test]
    fn boundary() {
        gate(10);
        gate(9);
    }

    #[test]
    fn far() {
        assert_eq!(gate(100), true);
    }
}

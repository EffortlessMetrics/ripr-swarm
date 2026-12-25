/// The last value of a stack.
pub fn take(values: &mut Vec<u8>) -> u8 {
    values.pop().expect("empty stack")
}

#[cfg(test)]
mod tests {
    use super::take;

    #[test]
    fn takes_the_last_value() {
        assert_eq!(take(&mut vec![1, 5]), 5);
    }

    #[test]
    #[should_panic(expected = "empty stack")]
    fn an_empty_stack_panics() {
        take(&mut Vec::new());
    }
}

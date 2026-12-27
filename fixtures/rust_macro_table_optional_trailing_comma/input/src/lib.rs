pub fn gate(n: u32) -> bool {
    n >= 10
}

#[cfg(test)]
mod tests {
    use super::*;

    macro_rules! gate_cases {
        ($($name:ident : $input:expr => $want:expr),* $(,)?) => {
            $(
                #[test]
                fn $name() {
                    assert_eq!(gate($input), $want);
                }
            )*
        };
    }

    gate_cases! {
        nine_is_closed: 9 => false,
        ten_is_open: 10 => true,
    }
}

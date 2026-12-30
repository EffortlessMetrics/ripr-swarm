<!-- section: Fixed -->
- Rust: a test that parses the text of a new or changed `FromStr` arm and pins the result, such as `assert_eq!("byte".parse::<Unit>().unwrap(), Unit::Byte)`, clears that arm. Each new text of the arm needs its own test (#5334).

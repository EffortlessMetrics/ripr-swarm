<!-- section: Fixed -->
- Rust: a test that pins the whole text of a value it builds, such as `assert_eq!(MyError::Empty.to_string(), "input was empty")`, clears a change to that text in `impl Display` (#5334).

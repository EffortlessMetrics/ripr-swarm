<!-- section: Fixed -->
- Rust: when a test already expects the message of the changed error, as in `assert_eq!(err.to_string(), "path is empty")` for `Err(PathError::Empty)`, the next step names that test and its line instead of asking for the exact error variant. The finding's class does not change (#22620).

<!-- section: Fixed -->
- Rust: a changed `Display` error message clears when a test pins its whole text through the function that returns the error, such as `assert_eq!(parse("").unwrap_err().to_string(), "input was empty")`. It read "No reachable tests were found" (#5334).

<!-- section: Fixed -->
- Rust: a test that binds the changed function's name (or a wrapper's) with a `for`, `match` arm, `if let`, `while let` or closure pattern and calls that local no longer counts as calling the function. A `for` binding inside an `assert!` argument could read `exposed` through a wrapper (#3727).

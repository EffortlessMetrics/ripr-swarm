<!-- section: Fixed -->
- Rust: a `let` inside a test attribute, such as an rstest `#[case({ let x = ..; x })]`, no longer stops the whole analysis in a build with overflow checks. It binds nothing in the test's body and is left out. (#23064)

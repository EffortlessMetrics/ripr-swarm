<!-- section: Fixed -->
- Rust: a test that binds the function under test to a local and calls it by that name (`let f = Type::func; assert_eq!(f(2), 3)`) is read like the direct call, not as "cannot tell" (#21498).

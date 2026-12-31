<!-- section: Fixed -->
- Rust: a macro call that mentions `assert_eq` or `vec` in its arguments no longer takes the credit from tests outside that call; only tests among its arguments, in files it mounts, or that use `vec!` in a `no_std` crate stay in doubt (#23459)

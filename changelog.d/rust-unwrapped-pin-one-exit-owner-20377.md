<!-- section: Fixed -->
- Rust: an exact check written through `.unwrap()` or `.expect("..")` beside a function with one exit that returns `Option` or `Result` (`assert_eq!(bump(2).unwrap(), 3)`) now earns what the wrapped check `assert_eq!(bump(2), Some(3))` earns, instead of `weakly_exposed`. A custom `Option`/`Result` type and an input the change cannot affect keep the refusal (#20377).

<!-- section: Fixed -->
- Rust: an unrelated `macro_rules!` definition (for example in a `#[macro_use] mod macros;` file) no longer turns an implicit loop or operator observer from `exposed` into `weakly_exposed` across the whole crate. A macro that is invoked, one nested in `assert!(..)` arguments, or one that shadows an allowlisted macro such as `vec!` still withholds the credit (#9407).

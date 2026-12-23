<!-- section: Fixed -->
- Rust: a `format!` or `to_string()` inside a `stringify!(..)` argument no longer counts as a test formatting a value through `Display`/`Debug`. `stringify!` never evaluates its argument, so the test does not run `fmt` (#20090).

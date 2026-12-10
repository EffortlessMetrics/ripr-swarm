<!-- section: Fixed -->
- Rust: a changed `let` returned by its function (alone or as a tuple element) no longer reads `exposed` from an exact assertion that never runs, such as one in an uncalled closure, an `if false` block, after a `return` or in a `#[should_panic]` test (#18859).

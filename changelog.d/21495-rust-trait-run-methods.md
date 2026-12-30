<!-- section: Fixed -->
- Rust: a changed trait method that no test calls by name, because a loop,
  formatting, a framework or a `dyn Trait` function runs it, now names a test
  to check first: one that holds a value of the type, or one that calls a
  method of that name on a value RIPR does not read. No class changes.
  (#21363, #21495)

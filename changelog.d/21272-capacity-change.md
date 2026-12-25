<!-- section: Fixed -->
- Rust: a change that only moves how much room a new collection reserves, such
  as `Vec::with_capacity(n)` to `Vec::with_capacity(n + 1)`, no longer reads
  `exposed` from an equality on the collection. A test file or a source file
  that reads `.capacity()` keeps the credit (#21272).

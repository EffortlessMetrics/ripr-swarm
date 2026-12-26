<!-- section: Fixed -->
- Rust: `assert_eq!(unit().render(5), "5 ms")` now counts as an exact check of `render`, as it did once `unit()` was bound to a local with its type written out. A receiver on which both versions return the same earns no credit in either form (#21722).

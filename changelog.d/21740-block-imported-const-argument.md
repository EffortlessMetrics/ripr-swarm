<!-- section: Fixed -->
- Rust: an exact assertion that both versions satisfy no longer reads
  `exposed` when its integer input is a `const` the test brings in by an item,
  such as a block's `use k::x;` or its own `const` (#21740). An import path that starts with a plain name is
  read only in packages on edition 2018 or later, and not where an
  `extern crate` binds the name.

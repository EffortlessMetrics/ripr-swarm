<!-- section: Fixed -->
- Rust: `#[macro_use] extern crate alloc;`, common in `no_std` crates, no
  longer withholds credit from every `assert!` and `assert_eq!` in the crate.
  A dependency renamed to `alloc` and `#[macro_use]` on any other crate still
  do. (#20652)

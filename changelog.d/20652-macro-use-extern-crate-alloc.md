<!-- section: Fixed -->
- Rust: `#[macro_use] extern crate alloc;` (the `no_std` crate's `alloc` gate) no longer makes every `assert!` / `assert_eq!` in the crate read "not credited". The `alloc` crate root exports only the standard `vec!` and `format!`, so it cannot rebind an assertion macro. A dependency renamed to `alloc` and `#[macro_use]` on any other crate still refuse (#20652).

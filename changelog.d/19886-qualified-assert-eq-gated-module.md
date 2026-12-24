<!-- section: Fixed -->
- Rust: in a test module behind a `#[cfg(feature = ..)]` gate that ripr
  cannot evaluate, `std::assert_eq!` and `core::assert_eq!` are now admitted
  like the bare `assert_eq!`, so such a test keeps its credit (#14613,
  #19886).

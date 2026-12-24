<!-- section: Fixed -->
- Rust: for a changed comparison, in a test file loaded through a
  `#[cfg(feature = ..)] mod` that ripr cannot evaluate, `std::assert_eq!`
  and `core::assert_eq!` are now admitted on the same terms as the bare
  `assert_eq!` (#14613, #19886).

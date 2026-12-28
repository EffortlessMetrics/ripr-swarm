<!-- section: Fixed -->
- Rust: a changed private helper called by `from_str` of `impl FromStr for T` is
  now related to the tests that call `T::from_str(..)`, instead of reading "No
  test is seen calling" it. The relation is reach only (#20723).

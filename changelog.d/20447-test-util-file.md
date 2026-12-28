<!-- section: Fixed -->
- Rust: a test helper kept in a file that only tests compile
  (`#[cfg(test)] mod test_util;`) and imported by another file's tests, such as
  `assert_eq!(version("1.0.0-alpha").is_prerelease(), true)`, now clears the
  finding as a helper in the test's own file already did (#20447).

<!-- section: Fixed -->
- Rust: a method tested on a value that a function builds, such as
  `assert_eq!(version("1.0.0-alpha").is_prerelease(), true)` with a test helper
  `fn version(text: &str) -> Version`, now clears the finding as
  `let v: Version = version(..)` already did. The helper may sit in the test
  file, in a `tests/util` module or in the library (#20447).

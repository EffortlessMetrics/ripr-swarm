<!-- section: Fixed -->
- Rust: `assert!(Version::parse("1.0.0-rc.1").unwrap().is_prerelease())` now
  clears the finding as the same check with `assert_eq!(.., true)` did. An
  `.unwrap()` or `.expect(..)` that only builds the value no longer makes the
  assertion read as "too weak". The same holds for an argument, such as
  `assert!(large("11".parse().unwrap()))` (#20447).

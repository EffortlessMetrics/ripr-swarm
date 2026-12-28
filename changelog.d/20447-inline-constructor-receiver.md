<!-- section: Fixed -->
- Rust: a test that builds the value inside its assertion, such as
  `assert_eq!(Version::parse("1.0.0-rc.1").unwrap().is_prerelease(), true)`,
  now clears the finding as the same `assert_eq!` with a `let` already did. So
  does one that names the type through its crate, `semver::Version::parse(..)`,
  which is how ripr's own guided repair writes the test (#20447).

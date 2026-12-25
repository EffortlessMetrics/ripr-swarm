<!-- section: Fixed -->
- A changed Rust match arm no longer reads `exposed` when its test pins it
  through an `assert_eq!` from a dependency renamed onto another package
  (for example `pretty_assertions = { package = "...", .. }`). The arm now
  asks the same drop-in question as a changed return value (#5429).

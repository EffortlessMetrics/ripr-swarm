<!-- section: Fixed -->
- Rust: an assertion with one value on both versions no longer credits the
  change when a constant or a guarded `match` arm takes part in it. For
  example, `n * 2` changed to `n + 2` and asserted as `f(TWO) == 4` with
  `const TWO: u64 = 2` reads `weakly_exposed`, because the test passes on both
  versions. An assertion that tells the versions apart keeps `exposed`
  (#21014).

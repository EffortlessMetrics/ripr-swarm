<!-- section: Fixed -->
- Rust: a changed struct field no longer reads `exposed` from an assertion at an
  input where both versions build the same value, such as `minor: minor * 2`
  changed to `minor: minor + 2` and asserted at `minor` 2. The test passes on
  both versions, so the finding reads `weakly_exposed`. An input that separates
  the versions keeps `exposed` (#20934).

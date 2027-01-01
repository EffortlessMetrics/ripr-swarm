<!-- section: Fixed -->
- TypeScript: a changed literal module constant (`const LIMIT = 100` to `101`)
  that tests reach through an exported one-expression function now reads
  `exposed` when an exact assertion holds for only one of the two values, and
  `weakly_exposed` with a request for a separating input when every exact
  assertion gives the same outcome for both. It read `static_unknown`, below a
  test that asserts nothing (#20531).

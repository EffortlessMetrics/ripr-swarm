<!-- section: Fixed -->
- TypeScript preview no longer suggests `toBe(expected)` beside a test that
  reads an array or object (`toEqual`, `toMatchObject`, `toHaveLength`). That
  check failed for every expected literal; the suggestion is now
  `toEqual(expected)`, or the structural check of the test's own library
  (#20864).

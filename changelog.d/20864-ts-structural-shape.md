<!-- section: Fixed -->
- TypeScript preview no longer suggests `toBe(expected)` beside a
  structural or partial check (`toEqual`, `toMatchObject`, `toHaveLength`), or
  where the changed line begins `return [` or `return {`. That check failed
  for every array or object literal; the suggestion is now
  `toEqual(expected)`, or the structural check of the test's own library
  (#20864).

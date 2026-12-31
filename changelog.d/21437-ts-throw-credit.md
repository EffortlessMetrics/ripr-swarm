<!-- section: Fixed -->
- TypeScript preview: `toThrow()`, `toThrow(RangeError)`, `toThrow('too big')`
  and `.not.toThrow()` earn `exposed` when the check passes on the changed code
  and fails on the old code, also for a function that the test reaches through
  its callers. They read `weakly_exposed` or `static_unknown` before (#21437).

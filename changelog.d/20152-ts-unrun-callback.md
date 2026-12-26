<!-- section: Fixed -->
- TypeScript: a changed `return` inside a callback is no longer read as the
  owner's own `return`, and a changed line in a callback the related tests
  never run (`s.split(',').filter(Boolean).map(...)` called with `''`) reads
  `weakly_exposed`, not `exposed` (#20152).

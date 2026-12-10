<!-- section: Fixed -->
- A JavaScript or TypeScript `assert.throws(fn, { message: '...' })` check no
  longer reads `exposed` for a changed error message when another line of the
  same function throws the pinned message too. The test can be satisfied by
  that unchanged line on both versions, so the edit now reads
  `weakly_exposed` (#18868).

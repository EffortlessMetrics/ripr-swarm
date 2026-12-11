<!-- section: Fixed -->
- A JavaScript or TypeScript error check such as
  `assert.throws(() => other(''), { message: '...' })` no longer credits a
  changed error message of a function the test calls only in another
  assertion. The check runs a different function and never reaches the
  edited line, so the edit now reads `weakly_exposed` (#18869).

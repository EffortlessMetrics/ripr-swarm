<!-- section: Fixed -->
- Rust: a function named like a method its changed return calls (`max`
  calling `.max()`, `sum`, `count`) no longer reads `exposed` from any exact
  assertion. The function's own name in the asserted call is not read as a
  mention of the changed expression (#20336).
  A `.max()` in the expected value of a test of `fn max` is no call of the
  function either, so the literal-input reading still applies to it.

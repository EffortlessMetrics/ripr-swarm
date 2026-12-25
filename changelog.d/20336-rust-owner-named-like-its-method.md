<!-- section: Fixed -->
- Rust: a function named like a method its changed return calls (`max`
  calling `.max()`, `sum`, `count`) no longer reads `exposed` from any exact
  assertion. The function's own name in the asserted call is not read as a
  mention of the changed expression (#20336).

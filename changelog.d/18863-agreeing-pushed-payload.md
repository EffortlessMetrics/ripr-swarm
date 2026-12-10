<!-- section: Fixed -->
- A Rust test that calls a pushing function once with literal arguments at
  which the old and the new pushed value are the same (`x * 2` edited to
  `x + 2`, called with 2) no longer reads as observing the changed value,
  whether the vector is a local with the parameter's name or a field of a
  local (`add(&mut b.0, 2)`). The finding reads `weakly_exposed`; a call that
  separates the two values keeps `exposed` (#18863).

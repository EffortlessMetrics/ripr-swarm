<!-- section: Fixed -->
- An added early-return guard (`if s == "-1" { return Err(E::Invalid(0)); }`)
  above a `str::parse` that already maps its failure to the same error no
  longer reads `exposed` when the tests run the function only on that input:
  the two versions are the same function there, and no change to the guard's
  condition changes what those tests see. A test on another input, and every
  other shape, keeps its reading (#20263).

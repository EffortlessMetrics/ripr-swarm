<!-- section: Fixed -->
- An added early-return guard (`if s == "-1" { return Err(E::Invalid(0)); }`)
  above a `str::parse` that already maps its failure to the same error no
  longer reads `exposed`, because the two versions are the same function. Other shapes keep their reading
  (#20263).

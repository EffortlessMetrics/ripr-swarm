<!-- section: Fixed -->
- TypeScript/JavaScript: adding or dropping a `+` term no longer reads
  `exposed` just because a tested call makes the term non-zero when the
  changed sum never reaches the returned value: a store to a local the
  owner does not return, a `return` inside a branch that some calls skip, or
  a sum passed through another call (`Math.sign(a + b)`,
  `(s + c).slice(0, 1)`). These now read `weakly_exposed` (#18872).

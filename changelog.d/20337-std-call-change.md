<!-- section: Fixed -->
- A Rust return value whose changed literal sits in a std method argument or a
  `format!` spec (`take(3)`, `replace('y', "")`, `checked_mul(3)`, `{n:>4}`) no
  longer reads `exposed` when every related test calls the function at inputs
  where both versions return the same value (#20337).

<!-- section: Fixed -->

- Python: a function that calls itself, or that a function of the same file
  calls back, no longer gets a `weakly_exposed` "no test input reaches this"
  reading from the test calls alone (predicate boundary, guarded arm, `match`
  arm, conditional-expression arm, membership, `is None`/`not` swap,
  `and`/`or` swap, removed term, closure argument, nested call, `match`
  alternatives): such a
  function runs the changed line with arguments no test spells, so the finding
  keeps the verdict the other rules give (#19548).

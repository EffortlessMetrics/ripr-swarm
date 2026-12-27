<!-- section: Fixed -->
- Python: an edited `and`/`or` operand that no test evaluates no longer reads
  `exposed` when the condition sits in `bool(...)`, `not (...)` or parentheses,
  as in `return bool(a or b == 2)` tested only with a true `a` (#21863).

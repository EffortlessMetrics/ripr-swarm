<!-- section: Fixed -->
- `ripr check` reuses the Python numeric coercion parse across changed comparisons
  in the same function, reducing check time on large in-function diffs (#16443).

<!-- section: Fixed -->
- `ripr check` routes a changed constant used as a comparison limit through
  the consumer's predicate stub (with `--was` when the old limit is known)
  instead of a return-value stub that names no separating input (#22282).
  When a weak existing test already reaches the boundary, `ripr check` prints
  weak-oracle guidance instead of a stub.
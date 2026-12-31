<!-- section: Fixed -->
- Python: a fixture or setup hook that always skips is now read when the skip
  is an annotated assignment, a `:=`, or sits inside a `with` or `try` that
  cannot swallow it (`with contextlib.nullcontext():`, `try` / `finally`). The
  test behind it no longer credits a change as `exposed` (#21610).

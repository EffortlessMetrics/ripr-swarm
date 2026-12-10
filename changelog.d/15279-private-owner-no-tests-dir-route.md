<!-- section: Fixed -->
- `ripr repair` no longer tells you to write the test "in a file in `tests/`"
  when the changed code is a private module or `pub(crate)` function: `tests/`
  cannot import it. The refusal now names a `#[cfg(test)]` module inside the
  crate (the crate's existing `src/tests.rs`-style test module when it declares
  one) and keeps the `ripr agent stub` command as the route (#15279).

<!-- section: Changed -->
- `ripr check` on a Rust repo with many tests is faster: a test helper that has a nested function, a `cfg` statement or an awaited `async` body is read once per run, not once for every test that calls it (#8629).

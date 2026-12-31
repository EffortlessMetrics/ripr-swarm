<!-- section: Changed -->
- `ripr check` on a Rust repo with many tests is faster: a test helper is read once per run, not once for every test that calls it, and a package's manifest is read once, not once per integration test file (#8629).

<!-- section: Changed -->
- In a Python or TypeScript project that has no tests, `ripr check` now asks for a first test, as it already did for Rust. It used to send the reader to the existing tests, where there was nothing to find (#20297).

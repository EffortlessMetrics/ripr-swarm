<!-- section: Fixed -->
- When a changed Rust file has a syntax error, `ripr check` and `ripr repair` now say to fix it first. They used to ask for a test, which cannot run until the file compiles (#23085).

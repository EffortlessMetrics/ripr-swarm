<!-- section: Fixed -->
- When ripr's parser reports a syntax error in a changed Rust file, `ripr check` and `ripr repair` now say to run `cargo check` and fix the error first. They used to ask for a test, which cannot run until the file compiles (#23085).

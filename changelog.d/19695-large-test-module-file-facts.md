<!-- section: Fixed -->
- Rust: a change beside a large test module no longer re-reads the whole file for every test body when checking whether a test fails whatever the code returns. A debug check of 2,000 tests in one module drops from about 37 s to 18 s, with the same findings (#19695).

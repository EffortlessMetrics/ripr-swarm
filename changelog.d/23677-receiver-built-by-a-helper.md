<!-- section: Fixed -->
- A Rust test that builds its object by a one-line helper of its own module (`fn cap_of(limit: u32) -> Cap { Cap::new(limit) }`), or names the limit by a constant beside it (`const LIMIT: u32 = 5;`), is credited for a changed limit like the test that writes both out. (#23677)

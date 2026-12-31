<!-- section: Fixed -->
- Rust: an integration test that loads one file of the library, `#[path = "../src/fixtures.rs"] mod fixtures;`, no longer makes every tested boundary of the package read `infection_unknown`. (#23334)

<!-- section: Fixed -->
- Rust: an integration test in a directory that loads a shared helper, `#[path = "../support.rs"] mod support;`, no longer makes every tested boundary of its package read `infection_unknown`. (#23178)

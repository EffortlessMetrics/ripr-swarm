<!-- section: Fixed -->
- Rust: an integration-test root that Cargo never builds because an explicit `[[test]]` took its name no longer counts as a second parent of a module a built target loads, and a file it alone loads through `#[path]` is no longer related evidence (#19642).

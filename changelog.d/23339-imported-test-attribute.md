<!-- section: Fixed -->
- Rust: a test module with `use test_log::test;` or `use tokio::test;` no longer reads `static_unknown`; its bare `#[test]` is read like `#[test_log::test]` or `#[tokio::test]`. (#23339)

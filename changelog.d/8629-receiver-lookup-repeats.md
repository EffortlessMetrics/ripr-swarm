<!-- section: Changed -->
- `ripr check` on a Rust change with many related tests is faster: the searches for another function of the same name and for what a test's module imports now run once each, not once per method call in every test (#8629).

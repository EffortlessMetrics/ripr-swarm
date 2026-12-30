<!-- section: Changed -->
- `ripr check` on a Rust change with many related tests is faster: how a test relates to a changed function is worked out once per function, not once per changed line, and the searches for another function of the same name and for what a test's module imports run once each, and test assertions that never name the changed method are no longer parsed (#8629).

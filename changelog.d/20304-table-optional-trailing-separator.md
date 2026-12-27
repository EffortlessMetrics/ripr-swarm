<!-- section: Fixed -->
- Rust: a `macro_rules!` test table whose matcher ends in an optional trailing separator, `$(,)?` or `$(;)?`, relates its generated tests again. Before, the changed function read "no test path" although those tests call it (#20304).

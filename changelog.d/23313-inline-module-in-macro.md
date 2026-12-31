<!-- section: Fixed -->
- Rust: a macro that holds a module with its items, a parameter named `path` or a field named `include` no longer counts as one that may load any file, which took the credit from every package when test data did not parse. (#23313)

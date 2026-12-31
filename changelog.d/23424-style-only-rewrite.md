<!-- section: Fixed -->
- Rust: a function that `cargo clippy --fix` or `cargo fmt` only wrote in another
  style is no longer reported as changed behavior: `match` to `let else` or `?`, a
  needless `return`, inline format arguments, added or removed braces and more. One
  such commit in semver gave 26 findings (#23424).
- Rust: methods that only changed places in a file are no longer reported when git
  shows the move in pieces. One such commit in humantime gave 46 findings (#23416).

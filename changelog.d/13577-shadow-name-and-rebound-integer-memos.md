<!-- section: Changed -->
- A Rust check reads each test file's alias and `macro_rules!` names once and
  answers the rebound-integer check once per owner, instead of once per
  (seam, related test, assertion). A small change to a large file such as
  `lsp/backend.rs` no longer runs PR evidence into its analysis timeout;
  findings are unchanged (#13577).

<!-- section: Fixed -->
- Rust helper-chain reach no longer treats a bare call as reaching a
  workspace callee when a local closure or binding shadows that name at the
  call site (#19913).
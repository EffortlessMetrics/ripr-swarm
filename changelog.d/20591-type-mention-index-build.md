<!-- section: Changed -->
- An MCP refresh on a large Rust workspace builds its index of trait-dispatch
  reach faster. The types a receiver holds are read once per type, and a use
  of a trait's syntax is recorded without copying every type name for every
  function. A worktree refresh after a one-line edit in polkadot-sdk went
  from about 64 s to 49 s with identical responses (#20591).

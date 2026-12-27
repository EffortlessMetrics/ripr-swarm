<!-- section: Fixed -->
- Rust: a deleted call or other side-effect change in a function that has a
  `cfg` twin of the same name no longer reads `exposed` from the tests that
  run the other twin. Every changed behavior in such a function now asks the
  shared `owner_may_be_swapped` gate, as returned tails already did, and reads
  `propagation_unknown` (`cfg_gated_owner`) when the gate is not settled. The
  twin the package's features provably compile keeps its credit (#20366).

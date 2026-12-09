<!-- section: Fixed -->
- A Rust file carrying a `cfg_attr` that only sets lint levels, docs or
  `no_std` (`#![cfg_attr(not(feature = "std"), no_std)]`, common in library
  crate roots) no longer blocks changed-constant credit for every function in
  it: a replaced constant tail pinned by an exact test now reads `exposed`
  instead of `propagation_unknown`. A `cfg_attr` that adds `cfg`, `derive`,
  `path` or any other attribute still refuses (#15274).

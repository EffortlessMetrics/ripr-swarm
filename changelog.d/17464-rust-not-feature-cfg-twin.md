<!-- section: Fixed -->
- A change to the `#[cfg(not(feature = "x"))]` twin of a Rust
  `#[cfg(feature = "x")]` function no longer reads `propagation_unknown`
  (`cfg_gated_owner`) when no manifest in the tree may enable `x`: not in
  the package's default features (directly or through another feature),
  not requested by a workspace member or a self dev-dependency, and no build
  script or `.cargo/config` that could set it. That twin is the one a
  default `cargo test` compiles, so an exact pin on it now gets the same
  credit as a function with no twin. A feature that may be on, an
  unreadable feature table, a `test` or target atom in the gate
  (`not(any(feature = "x", unix))`) and the `feature = "x"` twin itself
  keep the abstention (#17464).

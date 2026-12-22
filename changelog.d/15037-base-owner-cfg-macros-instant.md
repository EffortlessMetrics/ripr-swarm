<!-- section: Fixed -->
- A changed Rust function is no longer credited when a `cfg` can swap it for
  another one through a `cfg_if!` branch, a `use` a macro emits, a gated alias
  of a module that re-exports it, or a file that Instant mode does not index.
  These read as `propagation_unknown`, as a `cfg` on the `use` itself does
  (#15037).

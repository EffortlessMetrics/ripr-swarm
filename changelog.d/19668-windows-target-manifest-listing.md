<!-- section: Fixed -->
- Windows: a workspace root in the `\\?\` form no longer makes ripr lose its
  Cargo manifest inventory, which could read a change beside a
  `#[cfg(not(feature = ..))]` twin as `propagation_unknown` instead of
  `exposed` (#19665, #19668).

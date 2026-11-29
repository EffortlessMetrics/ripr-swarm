<!-- section: Fixed -->
- `ripr pilot` now reports an explicitly selected narrow root as incomplete
  when a changed production Rust file cannot be attributed to the analyzed
  package scope, and offers a verified correct-root recovery command instead
  of a false clean result (#16556).

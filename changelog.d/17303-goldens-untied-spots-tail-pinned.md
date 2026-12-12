<!-- section: Internal / CI -->
- `cargo xtask goldens check` now masks only the seam count of the "untied
  spots" repair refusal, so a change to its advice tail is golden drift
  instead of passing green (#17303).

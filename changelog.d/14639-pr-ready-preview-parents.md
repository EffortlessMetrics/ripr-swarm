<!-- section: Internal / CI -->
- `cargo xtask pr-ready --pr <N>` now refuses when GitHub's published merge
  preview is stale, meaning its parents are not exactly the current
  destination tip followed by the candidate head. It also reports when the
  PR state, destination or candidate changes during the preflight reads
  (#14639).

<!-- section: Internal / CI -->
- `cargo xtask goldens check` projects a nested Python project's canonical
  pytest route to the root-relative Windows form, so the fixture with a
  nested project no longer drifts on Windows (#15302).

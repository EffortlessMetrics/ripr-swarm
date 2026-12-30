<!-- section: Fixed -->
- `ripr agent verify`, `agent receipt`, `agent brief` and `agent repair` no
  longer print the raw OS error (`(os error N)`) when the root, a snapshot, the
  `--diff` file, `ripr.toml` or a workflow artifact cannot be read. A missing
  `agent verify --root` now reads "agent verify root X cannot be resolved (not
  found); pass an existing directory as --root" (#15255).

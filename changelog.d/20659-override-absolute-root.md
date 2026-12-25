<!-- section: Fixed -->
- A `[[overrides]]` row in `ripr.toml` (`path = "src/**"` or `crate = ".."`)
  now applies when ripr runs from a subdirectory or with an absolute
  `--root`; before, those runs fell back to the repository-wide severity
  and oracle settings (#20659).

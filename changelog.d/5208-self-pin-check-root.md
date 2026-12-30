<!-- section: Internal / CI -->
- `cargo xtask release-readiness` gives its `init-generator-self-pin` check a
  folder with a `Cargo.toml`. In an empty folder `ripr init` warns that there is
  nothing to analyze, and the check read that as a wrong version pin (#5208).

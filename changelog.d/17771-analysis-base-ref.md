<!-- section: Added -->
- `[analysis] base_ref = "develop"` in `ripr.toml` sets the default comparison base for a repository whose trunk is not `main` or `master`: an explicit `--base`/`--diff` still wins, a ref that does not resolve is refused naming the key, and `ripr check` says on stderr when the base came from `ripr.toml` (#17771).

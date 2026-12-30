<!-- section: Fixed -->
- `ripr config validate` without `--root` now validates the `ripr.toml` that `ripr check` and `ripr config show` load. From a workspace subdirectory it used to read a closer `ripr.toml` that analysis skips, so it could print `valid` for a file nothing uses or fail on one (#20508).

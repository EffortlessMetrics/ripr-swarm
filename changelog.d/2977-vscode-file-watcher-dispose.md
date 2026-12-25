<!-- section: Fixed -->
- VS Code extension: the `Cargo.toml` / `ripr.toml` file watcher is disposed with the language client that used it, so server restarts and failed startups no longer each leave a watcher behind (#2977).

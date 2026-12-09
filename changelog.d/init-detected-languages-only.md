<!-- section: Changed -->
- `ripr init` writes only the detected languages in `[languages] enabled` when
  the repository has no Rust (`["typescript"]` or `["python"]` instead of
  `["rust", "typescript"]`), keeps `rust` first when Rust is detected, and keeps
  `["rust"]` when nothing is detected. The generated `ripr.toml` comments no
  longer cite spec ids or Cargo features (#17751).

<!-- section: Fixed -->
- With no `ripr.toml`, a Python package below a Rust or TypeScript root, such as
  `python/pyproject.toml` beside a top-level `Cargo.toml` (polars, delta-rs),
  is analyzed when its files change. ripr used to leave Python off there and
  report no findings. Packages in test, fixture, example and documentation
  folders do not count, and an explicit `enabled` list still decides (#22769).

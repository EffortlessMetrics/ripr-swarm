<!-- section: Changed -->
- A `ripr.toml` without a `[languages] enabled` list keeps project detection,
  so a file that only tunes severities, oracles or suppressions no longer
  switches off the Python or TypeScript analysis the repository had with no
  file. An explicit list still replaces detection; `enabled = ["rust"]` opts
  out (#17356).

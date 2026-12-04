<!-- section: Fixed -->
- `ripr doctor` no longer leads with "no Cargo.toml found" and `cargo init` for a Python- or TypeScript-only repo whose `ripr.toml` is invalid: it falls back to detected languages, so the config error is the first problem reported ([ripr#16957](https://github.com/EffortlessMetrics/ripr/issues/16957)).

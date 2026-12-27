<!-- section: Fixed -->

- `ripr config validate` and `ripr doctor` now warn when `ripr.toml` has an empty `[languages] enabled` list, which leaves `ripr check` with no file to analyze, and name the fix (#17363).

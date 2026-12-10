<!-- section: Fixed -->
- `ripr receipt write` now prints the receipt JSON to stdout only under `--json` and otherwise prints one `Wrote <path>` line, and `ripr swarm queue` without `--language` now considers every language in the gap ledger instead of silently filtering to `python` (#17769).

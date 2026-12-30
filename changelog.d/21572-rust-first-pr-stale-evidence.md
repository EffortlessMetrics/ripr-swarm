### Fixed

- `ripr first-pr` no longer names a Rust gap again after you edit its test. When the named test or changed source is newer than the review cards, or than the gap ledger and the repo-exposure report behind it, it reports `stale evidence` with the command that refreshes them, as it does for Python and TypeScript. For a ledger of your own passed with `--gap-ledger` it prints no command, because rebuilding would overwrite that file (#21572).

<!-- section: Fixed -->
- Rust checks withhold credit for a push when the test empties, overwrites or swaps out the passed collection (`clear`, `truncate`, `mem::take`, an index write, ...) before reading it (#18524).

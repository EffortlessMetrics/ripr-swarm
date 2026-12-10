<!-- section: Fixed -->
- Rust checks withhold credit for a push when the test empties, overwrites or swaps out the passed collection (`clear`, `truncate`, `mem::take`, an index write, ...) before reading it (#18524). A later loan of the collection to a helper that is not shown to call the changed function also withholds credit (#18565).

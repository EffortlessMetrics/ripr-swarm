<!-- section: Fixed -->
- `ripr check --committed` on a dirty working tree, run on the branch that is its own comparison base, now prints the last-commit rerun with `--committed` (human `Safe next action`, agent `stop=` line and JSON `canonical_next_action.stop.scope_route`). Without it, `--base HEAD~1` read the dirty working tree instead of the last commit (#17001).

<!-- section: Fixed -->
- `ripr first-pr` no longer recommends a Python or TypeScript repair start
  under a `--root` below the Git top-level, where that start refuses before
  writing anything. It names the top-level to rerun from instead, in the same
  words as `ripr check` (#15488).

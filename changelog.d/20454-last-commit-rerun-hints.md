<!-- section: Fixed -->
- After a bare `ripr check` on a clean base branch analyzed the last commit,
  its `rerun with --format human-full` and `--format json` hints now carry
  `--base HEAD~1`. Following them used to report an empty range (#20454).

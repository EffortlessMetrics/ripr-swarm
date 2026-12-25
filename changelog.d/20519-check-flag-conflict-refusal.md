<!-- section: Fixed -->
- `ripr check --json` with two diff sources that cannot be used together, such
  as `--worktree --diff`, now writes the `conflicting_flags` refusal with a help
  step, as `ripr context` does. It used to report `analysis_failed`, which read
  as a failed run. Exit code and stderr are unchanged. (#20519)

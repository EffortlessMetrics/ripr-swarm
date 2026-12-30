<!-- section: Fixed -->
- The `ripr-check` Action now compares a manual, scheduled or first-push run on
  the default branch with that branch by name, so a repository on `trunk` or
  `develop` gets an empty diff instead of exit 2 or a comparison with a stale
  `main` (#20395).
- The `ripr-check` Action accepts `base: refs/heads/<branch>` and fetches that
  branch (#20408).

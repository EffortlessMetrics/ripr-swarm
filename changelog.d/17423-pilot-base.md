<!-- section: Fixed -->
- `ripr pilot` takes `--base REV` for its current change, and the
  `ripr reports ci-packet` pilot step passes the pull request's base
  (`origin/$GITHUB_BASE_REF`) like the check, review-comments and first-pr
  steps do. A pull request into a non-default branch used to get a pilot
  "current change" computed against the default branch (#17423).

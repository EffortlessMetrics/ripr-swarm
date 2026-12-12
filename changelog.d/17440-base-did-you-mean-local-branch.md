<!-- section: Fixed -->
- `ripr check --base main` in a repository whose branch is `master` (and the
  reverse), or a close typo of a local branch, now leads with
  "did you mean `master` (`--base master`)" instead of spelling and
  add-remote advice. With a remote configured, the fetch advice follows as
  the alternative (#17440).

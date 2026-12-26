<!-- section: Fixed -->
- `ripr check` no longer closes on `No findings: ripr checked no changed
  behavior.` when untracked source in an enabled language was left out. The
  closing line now says the result is not clean and names the `git add -N`
  command for those files and the rerun (#20830).

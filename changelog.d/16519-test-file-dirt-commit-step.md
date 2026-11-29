<!-- section: Fixed -->
- `ripr check` and `ripr pilot` no longer offer a repair start that an
  uncommitted test file refuses. When the selected test file, another test
  file outside the repair's edit surface, or an oversized file differs from
  HEAD, both surfaces now name that file's commit before the start (worded
  "commit your change" when it is a test file), and `pilot-summary.json`
  reports `commit_required` instead of `no_known_block`. A dirty tracked
  symlink offers no start and no commit, because no commit is known to record
  it as you have it (#16519).

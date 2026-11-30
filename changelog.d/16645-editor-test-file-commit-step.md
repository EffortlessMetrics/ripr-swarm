<!-- section: Fixed -->
- The editor no longer offers a repair start that an uncommitted test file
  refuses. When the selected test file, another test file outside the repair's
  edit surface, or an oversized file differs from HEAD, the "Start repair"
  code action is listed inert with that file's commit, and the seam hover
  names the same commit before the start, as `ripr check` and `ripr pilot`
  do. A clean answer is no longer reused from the editor's one-second cache,
  so a start disappears on the next request after a tracked test file
  changes (#16645).

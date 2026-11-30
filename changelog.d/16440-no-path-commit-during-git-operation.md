<!-- section: Fixed -->
- `ripr check`, `ripr pilot`, `ripr agent status` and the editor no longer
  print a `git commit -- <files>` step while a merge, cherry-pick or revert
  is in progress. Git refuses that commit during a merge or cherry-pick, and
  during a conflicted revert it ends the revert. They now name the operation
  with its own `--continue` and `--abort` commands and offer `git status`
  instead. A rebase stop keeps the commit step (#16440, #16570).

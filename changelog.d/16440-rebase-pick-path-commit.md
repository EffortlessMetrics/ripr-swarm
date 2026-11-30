<!-- section: Fixed -->
- `ripr check`, `ripr pilot`, `ripr agent status` and the editor no longer
  print a `git commit -- <files>` step that Git refuses when a rebase stop
  also has a merge or pick in progress (for example `git rebase -r` stopped
  on a merge, or a `git cherry-pick` run at an edit stop). They name the
  merge, the cherry-pick, or the rebase when the pick is the rebase's own,
  with its `--continue` and `--abort` commands instead (#16440).

<!-- section: Fixed -->
- `ripr doctor` and the `ripr check` warning now name an interrupted
  `git am` as an am, with `git am --continue` / `git am --abort`, instead of
  calling it a rebase and suggesting `git rebase --continue`, which Git
  refuses during an am. A conflicted `git revert` is now named too, with
  `git revert --continue` / `git revert --abort` (#17774).

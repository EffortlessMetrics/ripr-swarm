<!-- section: Fixed -->
- `ripr check` in a repository whose `core.worktree` setting points at a
  missing directory no longer calls it "a bare Git repository" and suggests
  `git worktree add`. It names the broken setting and the repair (fix the
  path, or `git config --unset core.worktree`). Bare repositories keep their
  work-tree route (#17408).

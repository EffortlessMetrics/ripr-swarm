<!-- section: Fixed -->
- `ripr check` and the editor no longer print a commit that would lose your
  staged work. When an uncommitted production file is staged apart from its
  working copy, has a staged-only mode change, or is untracked, a
  `git commit -- <file>` would record the working copy instead (or fail).
  Both surfaces now print neither that commit nor the repair start, and name
  the reason and a read-only `git diff --cached` or `git status` command,
  matching `ripr pilot` (#16518).

<!-- section: Fixed -->
- `ripr agent repair` in a repository with no commits now refuses in one plain line ("a repair attempt needs a committed base, and this repository has no commits yet; commit once, then rerun") instead of printing the failed `git rev-parse` invocation and Git's `fatal:` text first (#19448).

<!-- section: Security -->
- A cache directory that is laid out as a Git repository, or that sits below
  such a directory inside the work tree, is now refused and the run recomputes
  without it. Git could not list the enclosing work tree's tracked files from
  there (#17514).

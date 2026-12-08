<!-- section: Fixed -->
- `ripr check` no longer analyzes a source file stored in Git LFS as its
  pointer text. Such a file's diff holds only `oid sha256:...` pointer lines,
  and ripr used to report an actionable test gap on them. The file is now
  named as not analyzed, with the cause and a recovery, and the result is
  marked incomplete (#17383).

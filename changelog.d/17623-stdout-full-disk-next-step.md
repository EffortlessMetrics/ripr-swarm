<!-- section: Fixed -->
- A stdout write that fails for a reason other than a closed pipe (a full disk,
  a read-only file) now says to check where ripr's output goes and that the
  output is incomplete, instead of asking whether the reader is still open
  (#17623).

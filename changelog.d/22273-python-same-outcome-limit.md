<!-- section: Fixed -->
- Python: a changed limit comparison no longer reads `exposed` when every
  strong related call gets the same return or exception although a nested
  guard, a later check, an `elif`/`if` reshaping, a widened equality, or a
  stale operand on the old line would separate the headers. Constructors read
  through the same rule (#22273).
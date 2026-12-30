<!-- section: Fixed -->
- Python: a newly added function that contains a `for` loop is now read like any
  other new function. Before, one loop turned every changed line of the function
  into `static_unknown`, even when no test calls it. Only the loop header itself
  still has no verdict, and it now says why (#21869). A header that spans several
  lines still limits the whole function, with a reason that says so.
- Python: a wrapped comprehension line that begins with `for` no longer counts
  as a changed loop header of its function (#21869).

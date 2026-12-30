<!-- section: Fixed -->
- Python: a newly added function that contains a `for` loop no longer gives a
  reason about an old loop range that never existed. A strong test keeps its
  credit; where RIPR cannot tell, it says that it does not work out which items
  the loop visits (#21869).
- Python: a wrapped comprehension line that begins with `for` no longer counts
  as a changed loop header of its function, so the other changed lines of that
  function can be credited (#21869).

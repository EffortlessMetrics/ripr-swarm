<!-- section: Fixed -->
- Python: a test now earns `exposed` when the changed line reads a value the
  function computes itself, such as `text = value.strip()` before
  `len(text) <= 3`, and an assertion states what only one of the two versions
  returns (#21049). ripr evaluates the old and the new function on the tested
  call to decide. A method, a loop or a call it cannot evaluate keeps
  the class as it was.

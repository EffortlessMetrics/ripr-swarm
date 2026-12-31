<!-- section: Fixed -->
- Python: ripr now also evaluates `for` and `while` loops, comprehensions, format
  specifications such as `:.2f`, and lists and dicts that a function builds, when
  it compares the old and the new version of a changed line on the tested calls
  (#21137). An edit no tested call notices no longer reads `exposed` there, nor
  does a changed line that no tested call runs (#21521).

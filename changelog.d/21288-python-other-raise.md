<!-- section: Fixed -->
- Python: an added `raise`, or one written over several lines, no longer reads
  `exposed` because a test's `match=` pins another `raise` of the same function.
  ripr reads the whole statement and compares its message with each pattern
  (#21288).

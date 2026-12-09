<!-- section: Fixed -->
- Python preview: a source file saved with a UTF-8 byte-order mark (as some
  Windows editors write) reads the same as one without it. Before, a changed
  statement on line 1 lost its finding entirely, and a changed `.get()`
  default whose table sat on line 1 read a false `exposed` from a test that
  only reads a present key (#18305).

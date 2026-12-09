<!-- section: Fixed -->
- Default human `ripr check` names a hidden finding on removed code by its
  old line, as `./src/lib.rs (old line 67)`, matching the `Removed code`
  rows. The `Hidden:` list printed the head anchor instead, so a removal of
  several lines showed one current line for all of them and collapsed them
  into a single `(x2)` row (#17421).

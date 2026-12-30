<!-- section: Changed -->
- `ripr check` on a large Rust workspace starts faster from an empty cache:
  the question "does this test only call a same-named function of its own
  file" is now answered from one pass over the indexed functions when the
  test's file defines no such function, instead of comparing the test's path
  with every indexed function for each owner and test pair. A first check of
  a 76-line edit to one file of ripr's own source went from 123 s to 104 s.
  No finding changes (#8629).

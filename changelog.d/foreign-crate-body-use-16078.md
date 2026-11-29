<!-- section: Fixed -->
- A test that imports another crate's function inside its body
  (`use pricing::discount;` within the test function) is no longer related to
  a same-named workspace function by that import (#16078).

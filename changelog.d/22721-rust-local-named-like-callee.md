<!-- section: Fixed -->
- Rust: a changed call (`store(&mut self.rows, key, value + 1)`) no longer
  reads `exposed` because a test local has the callee's name
  (`let mut store = Cache::new(); assert_eq!(store.len(), 1)`). A name the
  changed line uses only to call a function now counts in an assertion only
  where the assertion calls it too, or where the local holds the changed
  function's own result (`let size = p.grow()`), so renaming the local no
  longer changes the reading (#22721).

<!-- section: Fixed -->
- A Rust test local that only shares the name of the changed function's
  collection parameter (`let v = vec![4]; assert_eq!(v, vec![4]);` after
  `add(&mut w, 2)`) is no longer read as observing what the function pushed.
  The finding reads `weakly_exposed`; an assertion on the collection the test
  passed with `&mut` keeps `exposed` (#18861).

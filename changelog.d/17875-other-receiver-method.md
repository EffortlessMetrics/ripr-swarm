<!-- section: Fixed -->
- A Rust test that calls the changed method on one value and then asserts on
  a same-named method of a value of another workspace type
  (`m.discount(5); assert_eq!(f.discount(100), 100);`) is no longer read as
  observing the change. The asserted method belongs to the other type, so
  the finding reads `reachable_unrevealed` instead of `exposed` (#17875).

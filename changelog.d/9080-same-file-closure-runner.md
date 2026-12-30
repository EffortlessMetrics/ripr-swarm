<!-- section: Fixed -->
- Rust: an assertion inside a closure is credited when the closure is handed to
  a function in the same file that does nothing but run it
  (`fn scope<F: FnOnce(&())>(f: F) { f(&()) }`). It used to be reported as a
  test gap (#9080).

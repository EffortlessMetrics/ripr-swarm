<!-- section: Fixed -->
- Rust: a changed argument of `callee(..)?` is no longer reported as a gap when a
  test already pins the exact `Err(..)` that `callee` builds. It reads
  `static_unknown`, and the advice no longer asks for an assertion the test
  has. (#20932)

<!-- section: Fixed -->
- For Rust returns below early guards, `ripr` now checks that a distinguishing
  input can reach the changed value before suggesting a new test. A recursive
  call with equal arguments can also keep credit when its result changes
  (#22612).

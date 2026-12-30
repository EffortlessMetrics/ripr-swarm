<!-- section: Fixed -->
- A Rust test stub for a condition with three or more parts (`a || b || c`)
  no longer asks for inputs that satisfy the whole condition: another part can
  do that, and the finished test then misses the change. It asks for inputs
  where only the changed part decides. Comments inside a condition written over
  several lines are left out of the stub's text (#22540).

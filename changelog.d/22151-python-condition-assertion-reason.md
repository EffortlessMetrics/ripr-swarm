<!-- section: Fixed -->
- When a changed Python `if`, `elif` or `while` line is weak, ripr no longer says that a strong test's
  assertion "does not observe the changed owner's output". It says that it cannot tell, names that
  test, and asks you to break the line and run it first (#22151).

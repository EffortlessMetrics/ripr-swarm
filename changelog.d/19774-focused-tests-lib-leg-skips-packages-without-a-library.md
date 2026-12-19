<!-- section: Internal / CI -->
- The manual `Focused Tests` lane's `lib` job skips a named package that has
  no library target. A dispatch with `packages=xtask` and both jobs used to
  fail the `lib` job at build time and turn `Focused tests result` red while
  every test passed in the other job (#19774).

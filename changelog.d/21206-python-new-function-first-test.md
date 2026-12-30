<!-- section: Added -->
- A new Python function that nothing in the workspace calls can now start a
  guided repair. `ripr check` asks for its first test, names the test of the
  same module to put it beside, and prints the `ripr agent repair` command. It
  starts only when nothing names the function outside its definition and its
  package's exports (#21206).

<!-- section: Fixed -->
- The test input `ripr check` suggests for a changed Rust condition now tells
  the old condition from the new. `10 <= value` changed to `11 <= value` suggested
  11, which passes on both versions; it now suggests 10. `ripr check` reads the
  old condition from the diff and prints it in the stub command as
  `--was CONDITION`. When more than the condition changed in the function, it
  names no input. A condition written over several lines keeps its own answer
  instead of getting a stub for another condition nearby (#21814).

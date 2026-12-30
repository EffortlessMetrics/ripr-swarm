<!-- section: Fixed -->
- `ripr pilot` no longer prints a repair command that `ripr agent repair` refuses, for a changed function that other code calls and no test reaches. It says to write the test by hand, and ranks a gap whose repair can start first. If `ripr check` does not finish within pilot's time limit, the command is still printed and `ripr agent repair` decides (#22136).

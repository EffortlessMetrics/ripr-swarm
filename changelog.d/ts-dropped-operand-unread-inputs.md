<!-- section: Fixed -->
- TypeScript: a change that only adds or drops a `&&` / `||` operand no longer
  says that no related test passes an input on which the operand decides. ripr
  evaluates only literal calls on simple returned expressions, so a test it
  does not evaluate (a member of an object argument, a callback over objects,
  a non-literal argument) may already pass one. The finding now says that ripr
  could not show such an input, names what it evaluates, and asks for a new
  case only if no test already has one. The class is unchanged (#23806).

<!-- section: Fixed -->
- TypeScript: a test that declares the changed function's name in an
  enclosing `describe` block (`const applyDiscount = () => 42`) no longer
  shows that local's assertion as an oracle for the changed function. The call
  runs the local, so the row now reads as a shadowed name (#6940).

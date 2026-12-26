<!-- section: Fixed -->
- TypeScript: a changed default parameter of a class method reads the same
  whether the method is written on one line or on several. An exact assertion on
  a call that omits the argument reads `exposed` in both when the old and new
  defaults give different results; a mix of calls that pass and omit it, or a
  result the default does not change, no longer reads `exposed` in the one-line
  form of a method, function or arrow (#20530).

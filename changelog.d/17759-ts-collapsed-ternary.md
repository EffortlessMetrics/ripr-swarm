<!-- section: Fixed -->
- TypeScript/JavaScript preview no longer reports `exposed` for a conditional
  `c ? a : b` collapsed to one arm when no related test call enters the removed
  arm. The finding reads `weakly_exposed` and names the condition and the
  removed arm. `exposed` stays only when the conditional is the whole value of
  a `return` that runs on every call and a test call's literal arguments select
  the removed arm and make the arms differ. Found on unjs/ufo `parseURL`, where no
  test passes `defaultProto` (#17759).

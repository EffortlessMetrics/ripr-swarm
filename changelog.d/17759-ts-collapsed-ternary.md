<!-- section: Fixed -->
- TypeScript/JavaScript preview no longer reports `exposed` for a conditional
  `c ? a : b` collapsed to one arm when no related test call enters the removed
  arm. The finding reads `weakly_exposed` and names the condition and the
  removed arm; a test call whose literal arguments select the removed arm and
  make the arms differ keeps `exposed`. Found on unjs/ufo `parseURL`, where no
  test passes `defaultProto` (#17759).

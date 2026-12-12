<!-- section: Fixed -->
- TypeScript/JavaScript: a `catch (undefined)` clause no longer switches off
  the unpinned literal-arm rule for the whole function. Only a
  `return undefined` inside that clause reads the caught value, so a changed
  literal arm after it that no assertion expects is no longer read as
  `exposed` (#15306).

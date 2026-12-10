<!-- section: Fixed -->
- JavaScript and TypeScript: an exact error payload such as
  `assert.throws(() => parseStrict(''), { message })` no longer marks a
  changed error in `parse` `exposed` just because the same test calls
  `parse` in another assertion. The payload must observe a call of the
  changed function; otherwise the finding reads `weakly_exposed` (#18869).

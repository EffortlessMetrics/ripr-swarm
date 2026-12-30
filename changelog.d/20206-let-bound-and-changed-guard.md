<!-- section: Fixed -->
- A Rust boundary test no longer reads `exposed` when a guard set with
  `let flag = true;` decides `flag || price >= 100`. Nor does it when a
  function's only change is an edit such as `!flag && price > 100` to
  `flag && price >= 100` that gives every call the same result as before.
  ripr reports `infection_unknown` and says why (#20206).

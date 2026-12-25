<!-- section: Fixed -->
- A Rust boundary test no longer reads `exposed` when a guard set with
  `let flag = true;` decides `flag || price >= 100`, or when an edit such as
  `!flag && price > 100` to `flag && price >= 100` gives every call the same
  result as before. ripr reports `infection_unknown` and says why, when that
  line is the function's only change and ripr can read every call (#20206).

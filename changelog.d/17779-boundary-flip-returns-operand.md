<!-- section: Fixed -->
- A JavaScript or TypeScript edit that only flips `<` and `<=` (or `>` and
  `>=`) in a guard whose branch returns one of the compared values, such as
  `if (value <= lo) return lo;`, no longer gets a ready repair packet asking
  for a `value == lo` assertion. At that input the branch returns the same
  value, so the two versions may agree on every input. The finding stays
  advisory and asks you to check by hand what the code after the guard
  returns there (#17779).

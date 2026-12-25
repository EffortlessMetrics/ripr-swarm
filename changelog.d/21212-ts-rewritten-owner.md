<!-- section: Fixed -->
- TypeScript: when several lines of a function changed and a test compares the function's whole result with an exact value, a line ripr cannot read now says "cannot tell" and names that test, instead of claiming a gap. A comparison with a parameter, a new guard that throws, a statement behind a condition and a `case` label no test names stay gaps (#21212).

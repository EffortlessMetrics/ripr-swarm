# RIPR-SPEC-0243 addendum: a list changed where it stands

**Running both versions (#23103).** `out.sort()`, `out.reverse()`, `out.fill(x)`,
`out.pop()`, `out.shift()` and `out.splice(..)` change a list that only the
variable `out` holds. The run steps back when another name, a member or the test
holds the same list.

**A printed value.** `console.log(t)` in a test is no check. The call may name
values, join them or hand them to `JSON.stringify`. Any other call, a member
(`t.x`) or an assignment in it leaves the test unread, and so does a file that
uses `console` for anything but such calls, for example a spy on it.

## Implementation Mapping

- `crates/ripr/src/analysis/language/typescript/version_run/interpreter/order.rs`:
  `rewrite`.
- `crates/ripr/src/analysis/language/typescript/classifier/owner_mentions/printed.rs`:
  `printing_calls`.

<!-- section: Fixed -->
- Boundary-input reading no longer credits values a test does not pass: an
  escaped char literal (`'\u{2C}'`) is one value instead of leaking the digits
  inside it, a lowercase wrapper around a row array (`normalize(&[(10, true)])`)
  and a non-ASCII callee (`café(10)`) compute their argument, a builder call
  continued on the next line, a row array handed to an opaque call
  (`check_all(&[(2, true)])`) and an owner passed as a path beside a deep row
  leave the boundary unresolved rather than a weak gap (#17997).

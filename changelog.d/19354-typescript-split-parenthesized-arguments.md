<!-- section: Fixed -->
- A TypeScript test that passes the boundary input through redundant
  parentheses (`pick((2))`) or wraps the call over several lines is read like
  the plain call, instead of as a ready repair for the check it already
  makes. A local whose value continues on the next line
  (`const r = pick(2)\n  * 0`) no longer reads `exposed` (#19354).

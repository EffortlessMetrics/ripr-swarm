<!-- section: Fixed -->
- Python, TypeScript and JavaScript: lines that only `black`, `prettier` or a style
  rule rewrote (quotes, wrapped calls, an `else` after `return`, braces around one
  statement) are no longer reported as changed behavior. One `prettier` commit in
  axios gave 115 findings and now gives 5 (#23485).

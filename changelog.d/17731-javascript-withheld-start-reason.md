<!-- section: Fixed -->
- `ripr check` names JavaScript, not TypeScript, inside the reason on the
  `no repair start offered` line of a JavaScript finding (for example
  `JavaScript preview has owner, ...`), matching the rest of that finding's
  block. TypeScript findings and JSON are unchanged (#17731).

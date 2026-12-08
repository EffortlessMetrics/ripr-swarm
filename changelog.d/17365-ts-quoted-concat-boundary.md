<!-- section: Fixed -->
- TypeScript: a quoted literal that is part of a concatenation (`kind === "a" + suffix`), or a `-` after a keyword-named property (`foo.delete - 1`), no longer yields a boundary hint naming a truncated operand. Python: an operand of matrix multiplication (`n < a @ b`) or a string literal containing a delimiter (`n < "a&&b"`) likewise names no boundary (#17365).

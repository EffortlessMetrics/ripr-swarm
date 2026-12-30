<!-- section: Fixed -->
- TypeScript: an edit that no tested input can show also stops reading `exposed` when the function uses constants or functions of a neighbouring file, reads the groups of a regular expression, uses `Map`, `Set` or built-in classes, or is tested over a table (`for..of`, `forEach`, `it.each`) none of whose rows shows the change (#18936, #21212).
- TypeScript: a line that every exact test returns before, such as a call added below `if (typeof item !== "object") return`, no longer reads `exposed` through an assertion on another function's result (#21282).

# RIPR-SPEC-0243 addendum: a guard on a row parameter hides only what it governs

**Rule 11a, after rule 11 (#22013).** A `test.each` / `it.each` callback may
test one of its row parameters. An assertion that such a test governs does not
run for every row, so its rows are not read and it earns no credit. An assertion
is governed when it sits in a branch, loop body or short-circuited operand the
test picks, when it follows a test whose branch can leave the callback
(`if (q > 10) return;`), when it calls something itself in such a branch
(`expect(q > 10 ? price(q) : 0)`), or when it reads a local that such a branch
filled with a call's result. A `throw` leaves the callback only inside a `try`,
because elsewhere it fails the test.

Every other assertion of the callback runs for every row and keeps its reading:
`(m, w) => { if (m) repo.get(1); expect(save(1)).toBe(w); }` reads one case per
row.

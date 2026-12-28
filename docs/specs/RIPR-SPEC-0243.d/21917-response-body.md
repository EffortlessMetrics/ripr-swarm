# RIPR-SPEC-0243 addendum: a status check does not witness a changed response body

It follows rule 24 of [RIPR-SPEC-0243](../RIPR-SPEC-0243-typescript-oracle-and-reach-rules.md).

**Rule 24a. A check of a response's status does not witness a change to its
body (#21917).** `return new Response("total " + n * 3, { status: 200 })` was
`n * 2`, and the test compares `(await load(2)).status` with `200`. It passes on
both versions, so the finding reads `weakly_exposed` and asks for a check of the
body. All of this must be read:

1. the changed line is in the first argument of `new Response(body, init)` or
   `Response.json(body, init)`, returned by the owner itself, and nothing else
   in the owner differs. Other owners in the file may change too, as long as
   every edit in the file replaces a line in place; an added or a removed line,
   and a comment or blank line edited on its own, keep the reading;
2. `init` is absent or an object literal without a spread or a computed key,
   and its `status` is absent or a number from 200 to 599 other than 204, 205
   and 304, which refuse a body;
3. both bodies consist of literals, names, members, operators, array and object
   literals and `JSON.stringify(..)`, built in the same way. They differ only
   in the values of literals, in property names, and between operators that
   throw on the same operands (`*` and `-`; `<`, `<=`, `>` and `>=`; an
   equality and its negation). The operands of a conditional or logical
   expression that may be left out are literals, and where the result is an
   operand of another operator, they have one type or a name alone makes the
   choice. A divisor is a literal or unchanged. A `toJSON` method that throws
   for one property name and not for another is not covered;
4. `Response` is the global in the owner's file and in the related test files,
   and other sources use it only as a type, a constructor or for its static
   methods. When the owner writes its body with `JSON.stringify` or
   `Response.json`, every source uses the name `JSON` only to read
   `JSON.stringify` and `JSON.parse`; a type member or an enum entry of that
   name keeps the reading too. No source takes every export of the owner's
   module, or of a module that re-exports the owner by name
   (`export { load } from "./m"`), at once in a form the scan recognises
   (`import * as`, `export *`, `require`, `import(..)`, `importActual`,
   `import.meta.glob`), whether by its path, by the name of its package or by
   an alias without a slash (`#api`, `$lib`). A file the scan does not read (a
   setup file inside a package, a test under `build/`) and a module path
   computed at run time are not covered;
5. every use of the owner in the workspace is an assertion that compares
   `status`, `ok`, `statusText`, `redirected`, `type`, `url` or
   `headers.get("<name>")` of its result: directly, through `await`, or through
   `.then((r) => r.status)`. The headers `content-type`, `content-length` and
   `etag` may come from the body. The closed form is the one of #18936
   (`owner_result_reaches_only`): any other mention of the owner, in a hook, a
   helper, a local, another test or another source, keeps the reading, and so
   does a status compared inside a `.then((r) => { .. })` block. In a table
   whose rows are read (`it.each([1, 2])`, `describe.each([1, 2])`), the
   check must write the owner call right inside `expect(`, with no callback
   after it on that line (#22369). One row that meets this answers for the line, so a `headers.get(name)` table with an
   `etag` row beside an ordinary one is read too.

Any other shape keeps its reading. Not covered: a test file that mocks a module
(`vi.mock`) or holds a template literal over several lines (#22369), which every
tagged-template table is, an `export default` owner, an owner whose name
another file also spells (a second route's `GET`, a comment), a status held in
a local before it is compared, methods, subclasses such as `NextResponse`, and
a `Response` held in a local before it is returned. Owner:
`typescript/response_body_guard.rs`, applied after the ladder in
`typescript/classifier.rs`.

## Tests

`crates/ripr/tests/typescript_response_body.rs` runs `ripr check` on each
read form, a table row, a synchronous owner and `Response.json`, and on the controls that
keep `exposed` (a body read in any form, a changed status, a status without a
body, a body built another way, another `Response`). Fixture
`typescript_vitest_response_status_only` is a RIPR-SPEC-0108 honesty-corpus
case.

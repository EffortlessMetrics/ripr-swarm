# Fixture: javascript_commonjs_untaken_branch

Spec: RIPR-SPEC-0243

Additional contract: RIPR-SPEC-0108; #17977.

## Given

A CommonJS module declares `price` and exports it with
`module.exports = { price }`. The changed line is the return inside the
`q > 100` arm. The CommonJS test file binds the runner, the assertion library
and the owner with file-level `const ... = require('<literal>')` statements,
and its only owner call is `price(2)` with an exact `assert.strictEqual`.

## When

Analyze the committed change in `diff.patch` with the TypeScript-family adapter.

## Then

One `reachable_unrevealed` finding with `language = "javascript"`: the only
related call leaves `q > 100` unmet, so the changed line never runs under the
tests. The file-level `require` bindings read like `import` statements and the
export statement reads like the `export` keyword, so the untaken-branch reader
(#8569, #10704) applies as it does to the ES-module spelling.

Separate executed evidence (not a ripr claim): `node --test` on this tree
passes with `q * 3` and with `q * 4`.

## Must Not

- Promote the exact assertion on `price(2)` into credit for the untaken arm.
- Relabel JavaScript findings as TypeScript.
- Infer a runtime mutation result from static evidence.

# Fixture: javascript_module_scope_loop_partial

Spec: RIPR-SPEC-0243

Additional contract: #17563.

## Given

A CommonJS module fills a lookup table in a module-scope loop (`for (let i = 0x80; i <= 0xff; i++) ALLOWED[i] = 1`) that the exported `isObsText` reads. The edit changes the bound to `i < 0xff`, so the node:test case `isObsText('\xff')` sees a different table.

## When

Analyze the committed change in `diff.patch` with the TypeScript adapter.

## Then

The loop belongs to no owner, so it produces no finding. The result discloses `typescript_owner_extraction_partial` with the shape `module-scope loop or branch` for `index.js`, so it reads as incomplete rather than as a complete result with no changed behavior.

## Must Not

- Report a complete, clean result with "no changed line is behavior ripr checks" for an edit to a module-scope loop.
- Infer a runtime mutation result from static evidence.

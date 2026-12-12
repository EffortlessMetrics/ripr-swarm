# Fixture: javascript_module_scope_branch_beside_callback

Spec: RIPR-SPEC-0243

Additional contract: #17563 (#17723 review).

## Given

A CommonJS module fills a lookup table in a module-scope branch. The branch also registers an arrow callback on another line (`callbacks.push(() => TABLE[0])`). The exported `first` reads the table. The edit changes the table write from `TABLE[0] = 1` to `TABLE[0] = 2`, so the node:test case `first() === 1` sees a different value.

## When

Analyze the committed change in `diff.patch` with the TypeScript adapter.

## Then

The changed write belongs to no owner. The arrow on the next line spans only its own line, so it cannot own the write. The result discloses `typescript_owner_extraction_partial` with the shape `module-scope loop or branch` for `index.js`, so it reads as incomplete rather than as a complete result with no changed behavior.

## Must Not

- Report a complete, clean result with "no changed line is behavior ripr checks" because the branch also holds a function.
- Infer a runtime mutation result from static evidence.

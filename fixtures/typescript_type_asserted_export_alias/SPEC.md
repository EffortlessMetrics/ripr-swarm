# Fixture: typescript_type_asserted_export_alias

Spec: RIPR-SPEC-0095

Additional contract: #17395.

## Given

`src/middleware/persist.ts` declares `const persistImpl = (...) => ...` and
exports it as `export const persist = persistImpl as unknown as Persist`, the
zustand middleware shape. `src/middleware.ts` star-exports the module. The
test imports `persist` from the barrel and calls it. The changed line is a
constant inside `persistImpl`.

## When

Analyze the committed change in `diff.patch` with the TypeScript adapter.

## Then

The test is related to the owner `persistImpl` through the re-export chain,
as it is for `export { persistImpl as persist }`. The finding is not
`no_static_path`: a `const` whose whole initializer is a module binding
behind type-only wrappers is the same value under a new name. It reads `exposed`,
because `persist(0).migrated` is `true` on the changed code alone (#22921).

## Must Not

- Report `no_static_path` for an owner that a test calls through a
  type-asserted export alias.
- Read `exposed` for an input that gives the same value on both versions.
- Infer a runtime mutation result from static evidence.

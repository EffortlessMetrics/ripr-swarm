# Fixture for an ES import named require

Spec: RIPR-SPEC-0095

## Given

The unchanged file `one.ts` binds the name `require` with a default ES
import. Its binding used to make the import reader call itself until the
parser worker exhausted its stack (#10724). The module it names is absent.

## When

`cargo xtask fixtures typescript_import_named_require` analyzes the
increment edit in `z.ts`. Only that file is in the diff.

## Then

The command completes and reports the changed return as `exposed`. The
exact-value assertion in `z.test.ts` supplies the evidence. The unrelated
import remains an ordinary ES binding. The import extraction unit test
`extract_imports_terminates_on_es_import_binding_require` checks its identity.

## Must Not

- Re-enter import extraction or exhaust the parser worker's stack when
  reading the default binding `require` in `one.ts`.
- Return an empty report or drop the finding for `increment` in `z.ts`
  because the unrelated import's target is absent.

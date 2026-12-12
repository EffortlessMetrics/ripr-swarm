# Fixture: typescript_jest_testmatch_relative

Spec: RIPR-SPEC-0095

Additional contract: #18845.

## Given

The file `src/tzOffset/tests.ts` matches no built-in test naming convention.
It calls `tzOffset(undefined)` and expects zero. Jest applies
`testMatch: ["src/**/tests.ts"]` to the absolute test path.

## When

Analyze the change from `return NaN` to `return 0` in `diff.patch`.

## Then

The one finding reads `no_static_path`. The relative pattern cannot match the absolute filename. The test supplies no coverage.

## Must Not

- Supply an implicit `<rootDir>/` prefix for the literal `src/**/tests.ts`.
- Credit the assertion in the unselected file or omit the finding for
  the changed return.

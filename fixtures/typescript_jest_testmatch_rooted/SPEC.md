# Fixture: typescript_jest_testmatch_rooted

Spec: RIPR-SPEC-0095

Additional contract: #18845.

## Given

The file `src/tzOffset/tests.ts` matches no built-in test naming convention.
It calls `tzOffset(undefined)` and expects zero. Jest applies
`testMatch: ["<rootDir>/src/**/tests.ts"]` to the absolute test path.

## When

Analyze the change from `return NaN` to `return 0` in `diff.patch`.

## Then

The one finding reads `exposed`. Jest expands `<rootDir>` to the absolute project root. The selected test pins the changed return value.

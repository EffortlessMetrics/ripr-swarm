# Fixture: typescript_vitest_collapsed_condition_undecided

Spec: RIPR-SPEC-0243

Rule: #13726 (a condition collapsed to `true` or `false` needs a tested input
on its other side).

## Given

`collect(values, out)` pushes `typeof value === "string" ? String(value) :
JSON.stringify(value)` for each value. The only related Vitest test collects
`["a"]` and asserts the result with the exact matcher `toEqual`.

The fixture workspace enables the TypeScript preview adapter via `ripr.toml`.

## When

```bash
ripr check \
  --root fixtures/typescript_vitest_collapsed_condition_undecided/input \
  --diff fixtures/typescript_vitest_collapsed_condition_undecided/diff.patch \
  --mode fast
```

## Then

The edit replaces the condition `typeof value === "string"` with `true`. The
only tested value is a string, so both versions push `"a"` and the suite
passes on the edit, as it did on the ufo `URL.searchParams` mutant (#13726).
Only a non-string value tells the versions apart. The finding reads
`weakly_exposed` and names the condition and the value it needs. Before
#13726 the exact oracle reaching the owner was credited `exposed`.

## Must Not

- Read `exposed` because an exact assertion observes the pushed values.

The expected class is pinned per finding (`expected/check.json`, checked by
`check-fixture-contracts`):

```expected-classes
probe:src_collect.ts:typescript_preview:b9b46842 -> weakly_exposed
```

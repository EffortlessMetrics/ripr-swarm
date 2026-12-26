# Fixture: typescript_vitest_added_search_element_unactivated

Spec: RIPR-SPEC-0243

Rule: #17417 (an added input-conditional alternative needs a tested input
that activates it).

## Given

The unjs/ufo `isRelative` shape (`src/utils.ts`). `isRelative` returns
`["./", "../"].some((prefix) => inputString.startsWith(prefix))`. The only
related Vitest test is a table test, `expect(isRelative(t.input)).toBe(t.out)`,
whose rows are `/`, `.//`, `../test` and `https://`.

The fixture workspace enables the TypeScript preview adapter via `ripr.toml`.

## When

```bash
ripr check \
  --root fixtures/typescript_vitest_added_search_element_unactivated/input \
  --diff fixtures/typescript_vitest_added_search_element_unactivated/diff.patch \
  --mode fast
```

## Then

The edit adds the element `".../"` to the searched prefix list. It changes
the result only for an input that starts with `.../`, and no table row holds
`.../`, so the suite passes on the edit, as ufo's 489 tests did (#17417). The
finding reads `weakly_exposed`, names the added element and the activating
input, and withholds the repair packet: another exact assertion on a tested
input would not tell the versions apart. Before #17417 the exact oracle
reaching the owner was credited `exposed` ("no repair to make").

## Must Not

- Read `exposed` because an exact assertion reaches the owner.
- Emit a repair packet that targets the changed value on a tested input.

The expected class is pinned per finding (`expected/check.json`, checked by
`check-fixture-contracts`):

```expected-classes
probe:src_utils.ts:typescript_preview:d23aef0e -> weakly_exposed
```

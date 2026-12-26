# Fixture: typescript_vitest_replace_chain_written_unactivated

Spec: RIPR-SPEC-0243

Rule: #17589 (the #17417 activating input set is widened, not dropped).

## Given

`escapeText` appends `.replace(/;/g, "")` to `text.replace(/&/g, "&amp;")`. The
only related Vitest test asserts `escapeText("plain")` is `"plain"` with the
exact matcher `toBe`.

The fixture workspace enables the TypeScript preview adapter via `ripr.toml`.

## When

```bash
ripr check \
  --root fixtures/typescript_vitest_replace_chain_written_unactivated/input \
  --diff fixtures/typescript_vitest_replace_chain_written_unactivated/diff.patch \
  --mode fast
```

## Then

The earlier replacement writes `;` for an input holding `&`, so the activating
inputs are those holding `;` or `&`. `"plain"` holds neither and returns
`"plain"` on both versions, so the suite passes on the edit. The finding reads
`weakly_exposed` and withholds the repair packet. Its control
`typescript_vitest_appended_replace_chain_written_control` tests `"a&b"` and
keeps `exposed`.

## Must Not

- Read `exposed` because an exact assertion reaches the owner.

The expected class is pinned per finding (`expected/check.json`, checked by
`check-fixture-contracts`):

```expected-classes
probe:src_escape.ts:typescript_preview:f3fe848d -> weakly_exposed
```

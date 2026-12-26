# Fixture: typescript_vitest_appended_replace_chain_written_control

Spec: RIPR-SPEC-0243

Rule: #17589 (the #17417 added-alternative rule reads only shapes whose
activating input must hold the added text).

## Given

`escapeText` appends `.replace(/;/g, "")` to `text.replace(/&/g, "&amp;")`. The
related Vitest test asserts `escapeText("a&b")` is `"a&amp;b"` with the exact
matcher `toBe`.

The fixture workspace enables the TypeScript preview adapter via `ripr.toml`.

## When

```bash
ripr check \
  --root fixtures/typescript_vitest_appended_replace_chain_written_control/input \
  --diff fixtures/typescript_vitest_appended_replace_chain_written_control/diff.patch \
  --mode fast
```

## Then

`escapeText("a&b")` is `"a&amp;b"` on the old version and `"a&ampb"` on the
new one: the earlier replacement writes the `;` that the appended call
removes, so an input without `;` activates it. The rule reads an appended
replace only when the chain before it cannot write the needle, and the
finding keeps `exposed`.

## Must Not

- Lower the finding to `weakly_exposed` as an unactivated added
  alternative: the tested input changes the result without holding the added
  text.

The expected class is pinned per finding (`expected/check.json`, checked by
`check-fixture-contracts`):

```expected-classes
probe:src_escape.ts:typescript_preview:f3fe848d -> exposed
```

# Fixture: typescript_vitest_appended_replace_unactivated

Spec: RIPR-SPEC-0243

Rule: #17417 (an added input-conditional alternative needs a tested input
that activates it).

## Given

`escapeText` (`src/escape.ts`) returns `text.replace(/&/g, "&amp;")`. The only
related Vitest test asserts exact values for `escapeText("a&b")` and
`escapeText("plain")`.

The fixture workspace enables the TypeScript preview adapter via `ripr.toml`.

## When

```bash
ripr check \
  --root fixtures/typescript_vitest_appended_replace_unactivated/input \
  --diff fixtures/typescript_vitest_appended_replace_unactivated/diff.patch \
  --mode fast
```

## Then

The edit appends `.replace(/~/g, "&#126;")`. It changes the result only for an
input that holds `~`, and no tested input does, so the suite passes on the
edit. The finding reads `weakly_exposed`, names the appended call and the
activating input, and withholds the repair packet.

## Must Not

- Read `exposed` because an exact assertion reaches the owner.

The expected class is pinned per finding (`expected/check.json`, checked by
`check-fixture-contracts`):

```expected-classes
probe:src_escape.ts:typescript_preview:d577a2dc -> weakly_exposed
```

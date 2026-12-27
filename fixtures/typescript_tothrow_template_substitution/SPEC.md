# Fixture: typescript_tothrow_template_substitution

Spec: RIPR-SPEC-0097

## Given

The same deleted `throw` as `typescript_tothrow_template_message`, but the
related Vitest test pins the message with a template literal that holds a
`${...}` substitution:

```ts
expect(() => trimEnd('hello', 'ab')).toThrow(`The ${"'chars'"} parameter should be a single character string.`);
```

The fixture workspace enables the TypeScript preview adapter via
`ripr.toml`.

## When

```bash
cargo xtask fixtures typescript_tothrow_template_substitution
```

or:

```bash
ripr check \
  --root fixtures/typescript_tothrow_template_substitution/input \
  --diff fixtures/typescript_tothrow_template_substitution/diff.patch \
  --mode fast
```

## Then

ripr does not evaluate substitutions, so the payload is not a fixed
message it can read. The assertion keeps the `broad_error` / weak reading
and the deleted throw reads `weakly_exposed` (#18987 control).

## Must Not

- Read a template with substitutions as a fixed message, or promote the
  finding to `exposed`.
- Claim runtime mutation confidence or Rust parity.
- Emit an actionable repair packet (TS stays preview-tier advisory).

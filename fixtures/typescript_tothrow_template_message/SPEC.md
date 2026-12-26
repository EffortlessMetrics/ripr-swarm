# Fixture: typescript_tothrow_template_message

Spec: RIPR-SPEC-0097

## Given

A TypeScript function (es-toolkit `trimEnd`) loses its
`throw new Error(...)` guard. The related Vitest test pins the message with
a template literal that has no `${...}` substitution:

```ts
expect(() => trimEnd('hello', 'ab')).toThrow(`The 'chars' parameter should be a single character string.`);
```

The fixture workspace enables the TypeScript preview adapter via
`ripr.toml`.

## When

```bash
cargo xtask fixtures typescript_tothrow_template_message
```

or:

```bash
ripr check \
  --root fixtures/typescript_tothrow_template_message/input \
  --diff fixtures/typescript_tothrow_template_message/diff.patch \
  --mode fast
```

## Then

A template literal with no substitution is exactly a string, so the
`toThrow` argument reads as `exact_error_variant` / strong, the same as the
message in quotes, and the deleted throw reads `exposed` (#18987).

## Controls (must NOT flip to exposed)

- A template literal with a `${...}` substitution, or one holding a
  backslash escape, keeps the `broad_error` / weak reading.
- On a message-only change, a template payload that is a substring of
  neither the old nor the new message stays `broad_error` / weak, as a
  quoted payload does (covered by
  `typescript::tests::error_payload_tests`).

## Must Not

- Read a template with substitutions as a fixed message.
- Claim runtime mutation confidence or Rust parity.
- Emit an actionable repair packet (TS stays preview-tier advisory).

# Fixture: typescript_bit_mask_seen_flag_control

Spec: RIPR-SPEC-0243

Additional contract: RIPR-SPEC-0108; #22885.

## Given

`canWrite` in `src/access.ts` asks for another flag of a bit mask.
The only test asks with one of the two flags.

## When

Analyze the committed change in `diff.patch` with the TypeScript adapter.

## Then

The finding stays `exposed`: a mask of 4 gives `false` before the change and
`true` after it.

The honesty corpus keeps this control credited.

Separate executed evidence, recorded when the fixture was added (vitest
5.1.2): `npx vitest run` fails before the change and passes after it.

```expected-classes
probe:src_access.ts:typescript_preview:82659875 -> exposed
```

## Must Not

- Withdraw credit from a test whose mask tells the two flags apart.
- Infer a runtime mutation result from static evidence.

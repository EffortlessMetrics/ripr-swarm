# Fixture: typescript_bit_mask_unseen_flag

Spec: RIPR-SPEC-0243

Additional contract: RIPR-SPEC-0108; #22885.

## Given

`canWrite` in `src/access.ts` asks for another flag of a bit mask.
The only test asks with no flag set and with all of them.

## When

Analyze the committed change in `diff.patch` with the TypeScript adapter.

## Then

The finding is not `exposed`: both masks give the same answer before and after
the change (RIPR-SPEC-0243, running both versions).

Separate executed evidence, recorded when the fixture was added (vitest
5.1.2): `npx vitest run` passes before the change and after it.

```expected-classes
probe:src_access.ts:typescript_preview:82659875 -> weakly_exposed
```

## Must Not

- Credit a test whose masks hold both flags or neither.
- Infer a runtime mutation result from static evidence.

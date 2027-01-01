# Fixture: typescript_object_assign_other_member

Spec: RIPR-SPEC-0243

## Given

The same `AppService` change as `typescript_object_assign_stub`, but the
test's `Object.assign(service, { label: "x" })` writes another member
(issue #19707). `service.getHello()` still runs the changed method, and the
exact assertion fails on the edit.

## When

```bash
ripr check \
  --root fixtures/typescript_object_assign_other_member/input \
  --diff fixtures/typescript_object_assign_other_member/diff.patch \
  --mode fast --json
```

## Then

- the finding reads `exposed`: an assign that names only other members does
  not replace `getHello`.

## Must Not

- Read `no_static_path` for this test.
- Claim a runtime mutation outcome from static evidence.

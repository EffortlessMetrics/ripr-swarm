# Fixture: typescript_object_assign_stub

Spec: RIPR-SPEC-0243

## Given

`src/app.service.ts` declares `class AppService` whose `getHello` greeting
fallback changes from `'World'` to `'Earth'` (issue #19707). The test builds
`const service = new AppService()`, then replaces the method with
`Object.assign(service, { getHello: () => 'Hello, World!' })` and asserts
`expect(service.getHello()).toBe('Hello, World!')`. The asserted call runs
the stub, so the test passes on the edit.

## When

```bash
ripr check \
  --root fixtures/typescript_object_assign_stub/input \
  --diff fixtures/typescript_object_assign_stub/diff.patch \
  --mode fast --json
```

## Then

- the finding reads `no_static_path` with no related test: a member an
  `Object.assign` source names is a replaced method.

## Must Not

- Relate the test through the stubbed receiver or promote the finding.

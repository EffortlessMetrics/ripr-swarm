# Fixture: typescript_nest_testing_module_body

Spec: RIPR-SPEC-0243

## Given

The same `AppService` change as `typescript_nest_testing_module_get`, but
the test callback builds the service itself (issue #18085, body form): it
compiles `Test.createTestingModule({ providers: [AppService] })` into a
`const` module and declares `const service =
module.get<AppService>(AppService)`, then asserts
`expect(service.getHello()).toBe('Hello, World!')`, which fails on the edit.

## When

```bash
ripr check \
  --root fixtures/typescript_nest_testing_module_body/input \
  --diff fixtures/typescript_nest_testing_module_body/diff.patch \
  --mode fast --json
```

## Then

- the finding reads `exposed`: the body's one declaration of `service`
  holds the module's own `AppService` instance, so it is a receiver of the
  class like `new AppService()`, and the exact assertion observes the
  returned greeting.

## Must Not

- Read `no_static_path` or claim that no related test reaches the change.
- Claim a runtime mutation outcome from static evidence.

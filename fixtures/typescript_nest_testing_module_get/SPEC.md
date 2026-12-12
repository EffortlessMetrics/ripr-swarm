# Fixture: typescript_nest_testing_module_get

Spec: RIPR-SPEC-0243

## Given

`src/app.service.ts` declares the NestJS provider `@Injectable() class
AppService` whose `getHello` greeting fallback changes from `'World'` to
`'Earth'` (issue #18085). The spec builds the service the way NestJS
generates it: a `beforeEach` compiles
`Test.createTestingModule({ providers: [AppService] })` into a `const`
module and writes `service = module.get<AppService>(AppService)`. The test
asserts `expect(service.getHello()).toBe('Hello, World!')`, which fails on
the edit.

## When

```bash
ripr check \
  --root fixtures/typescript_nest_testing_module_get/input \
  --diff fixtures/typescript_nest_testing_module_get/diff.patch \
  --mode fast --json
```

## Then

- the finding reads `exposed`: `module.get(AppService)` hands back the
  module's own `AppService` instance, so `service` is a receiver of the
  class like `new AppService()`, and the exact assertion observes the
  returned greeting.

## Must Not

- Read `no_static_path` or claim that no related test reaches the change.
- Claim a runtime mutation outcome from static evidence.

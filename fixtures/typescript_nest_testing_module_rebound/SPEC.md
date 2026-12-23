# Fixture: typescript_nest_testing_module_rebound

Spec: RIPR-SPEC-0243

## Given

The same `AppService` change, with the test body declaring `let service =
module.get<AppService>(AppService)` from a testing module it compiles and
then reassigning `service = new OtherService()` before the assertion
(issue #18085, body form). The asserted call runs `OtherService.getHello`,
so the test never runs the changed method.

## When

```bash
ripr check \
  --root fixtures/typescript_nest_testing_module_rebound/input \
  --diff fixtures/typescript_nest_testing_module_rebound/diff.patch \
  --mode fast --json
```

## Then

- the finding reads `no_static_path` with no related test: a body local
  written more than once is not a receiver of the class.

## Must Not

- Relate the test through the reassigned local or promote the finding.

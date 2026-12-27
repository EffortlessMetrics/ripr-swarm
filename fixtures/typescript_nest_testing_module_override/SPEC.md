# Fixture: typescript_nest_testing_module_override

Spec: RIPR-SPEC-0243

## Given

The same `AppService` change as `typescript_nest_testing_module_get`, but
the spec's testing module replaces the provider before compiling:
`.overrideProvider(AppService).useValue({ getHello: () => 'Hello, World!' })`
(issue #18085). `module.get(AppService)` then hands back the stub, so the
test never runs the changed method.

## When

```bash
ripr check \
  --root fixtures/typescript_nest_testing_module_override/input \
  --diff fixtures/typescript_nest_testing_module_override/diff.patch \
  --mode fast --json
```

## Then

- the finding reads `no_static_path` with no related test: an overridden
  provider is not a receiver of the class.

## Must Not

- Relate the test through the overridden provider or promote the finding.

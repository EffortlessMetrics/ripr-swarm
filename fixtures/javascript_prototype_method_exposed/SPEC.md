# Fixture: javascript_prototype_method_exposed

Spec: RIPR-SPEC-0243

## Given

A CommonJS constructor function `Negotiator` is the module's whole export and receives `first` through `Negotiator.prototype.first = function first() {...}` (#17565, negotiator shape). The diff changes `set[0]` to `set[1]` inside `first`. One test calls `new Negotiator(['a', 'b']).first()` and one calls `negotiator.first()` on a `const` bound to `new Negotiator(...)`, each under `assert.strictEqual(..., 'a')`. The real `node --test` run of the edit fails.

## When

`cargo xtask fixtures javascript_prototype_method_exposed` analyzes the changed line through the real CLI.

## Then

The prototype method is extracted as an instance method owner of `Negotiator`; both tests relate through the class-method receiver relation and the finding reads `exposed` with an exact-value oracle.

```expected-classes
probe:lib_negotiator.js:typescript_preview:354178fa -> exposed
```

## Must Not

- Report `member-assigned function` partial analysis for an admitted prototype method.
- Emit a repair packet or receipt command for the preview finding.

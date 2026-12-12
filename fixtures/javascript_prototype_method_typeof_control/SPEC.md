# Fixture: javascript_prototype_method_typeof_control

Spec: RIPR-SPEC-0243

## Given

The same `Negotiator` module; the diff changes `first`, and the only test asserts `typeof new Negotiator(['a', 'b']).first === 'function'` without calling it. The real `node --test` run of the edit passes.

## When

`cargo xtask fixtures javascript_prototype_method_typeof_control` analyzes the changed line through the real CLI.

## Then

`first` is owned and analyzed, but the property read is not a call: the finding stays `no_static_path`.

```expected-classes
probe:lib_negotiator.js:typescript_preview:354178fa -> no_static_path
```

## Must Not

- Credit a property read or `typeof` check as observing the method's return value.
- Promote the finding to `exposed`.

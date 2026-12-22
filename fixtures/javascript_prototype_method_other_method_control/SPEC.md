# Fixture: javascript_prototype_method_other_method_control

Spec: RIPR-SPEC-0243

## Given

The same `Negotiator` module; the diff changes `first`, but the only test calls `new Negotiator(['a', 'b']).last()`. The real `node --test` run of the edit passes.

## When

`cargo xtask fixtures javascript_prototype_method_other_method_control` analyzes the changed line through the real CLI.

## Then

`first` is owned and analyzed, but no test reaches it: the finding stays `no_static_path`.

```expected-classes
probe:lib_negotiator.js:typescript_preview:354178fa -> no_static_path
```

## Must Not

- Credit the `last()` call to the changed `first` method.
- Promote the finding to `exposed` or `weakly_exposed`.

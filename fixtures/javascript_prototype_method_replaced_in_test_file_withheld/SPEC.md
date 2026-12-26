# Fixture: javascript_prototype_method_replaced_in_test_file_withheld

Spec: RIPR-SPEC-0243

## Given

The `Negotiator` module of `javascript_prototype_method_exposed`; the diff changes `set[0]` to `set[1]` inside `first`. The test file replaces the method at its top level, outside any test body, with `Negotiator.prototype.first = function () { return 'a'; };` and then asserts `new Negotiator(['a', 'b']).first()` is `'a'` (#18227, row 1). The real `node --test`, Jest and Vitest runs pass on the old and the new body.

## When

`cargo xtask fixtures javascript_prototype_method_replaced_in_test_file_withheld` analyzes the changed line through the real CLI.

## Then

`first` is owned, but the call runs the replacement, so the class-method relation is withheld and the finding stays `no_static_path`.

```expected-classes
probe:lib_negotiator.js:typescript_preview:354178fa -> no_static_path
```

## Must Not

- Credit the test with observing the changed method body.
- Promote the finding to `exposed` or `weakly_exposed`.

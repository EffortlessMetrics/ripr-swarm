# Fixture: javascript_class_source_prototype_escape_withheld

Spec: RIPR-SPEC-0243

## Given

`lib/negotiator.js` declares `class Negotiator` with a method `first`, then hands the prototype to a helper that replaces that method through its own parameter: `function patch(target) { target.first = function () { return 'a'; }; }` and `patch(Negotiator.prototype);` before `module.exports = Negotiator;` (#19486). The diff changes `set[0]` to `set[1]` inside the class body's `first`; the test asserts `new Negotiator(['a', 'b']).first()` is `'a'`. The real `node --test` run of this test passes on the old and the new body; the Jest and Vitest runs of the same source shape are recorded in `crates/ripr/tests/typescript_class_source_prototype_writes.rs`.

## When

`cargo xtask fixtures javascript_class_source_prototype_escape_withheld` analyzes the changed line through the real CLI.

## Then

`first` is owned, but the file hands a prototype to a call that may write any member of it, so the call under test may run the written value: the related test stays listed but earns no credit, so the finding reads `static_unknown` (rule 29, #20492).

```expected-classes
probe:lib_negotiator.js:typescript_preview:354178fa -> static_unknown
```

## Must Not

- Credit the test with observing the changed method body.
- Promote the finding to `exposed` or `weakly_exposed`.

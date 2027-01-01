# Fixture: javascript_class_source_prototype_assign_withheld

Spec: RIPR-SPEC-0243

## Given

`lib/negotiator.js` declares `class Negotiator` with a method `first`, then replaces that method with `Object.assign(Negotiator.prototype, { first: function () { return 'a'; } });` before `module.exports = Negotiator;` (#19460, table 1). The diff changes `set[0]` to `set[1]` inside the class body's `first`; the test asserts `new Negotiator(['a', 'b']).first()` is `'a'`. The real `node --test`, Jest and Vitest runs pass on the old and the new body.

## When

`cargo xtask fixtures javascript_class_source_prototype_assign_withheld` analyzes the changed line through the real CLI.

## Then

`first` is owned, but the file writes to a prototype without a top-level `Negotiator.prototype.first = ...` statement, so the call may run the written value: the related test stays listed but earns no credit, so the finding reads `static_unknown` (rule 29, #20492).

```expected-classes
probe:lib_negotiator.js:typescript_preview:354178fa -> static_unknown
```

## Must Not

- Credit the test with observing the changed method body.
- Promote the finding to `exposed` or `weakly_exposed`.

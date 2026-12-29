# Fixture: javascript_prototype_method_export_object_write_partial

Spec: RIPR-SPEC-0243

## Given

The `Negotiator` module of `javascript_prototype_method_exposed`, whose source ends with `var key = 'first'; module.exports.prototype[key] = function () { return 'a'; };`: the file replaces its own prototype method through the export object and a computed key (#18227, row 4). The diff changes `set[0]` to `set[1]` inside the first `first`; the test asserts `new Negotiator(['a', 'b']).first()` is `'a'`. The real `node --test`, Jest and Vitest runs pass on the old and the new body.

## When

`cargo xtask fixtures javascript_prototype_method_export_object_write_partial` analyzes the changed line through the real CLI.

## Then

The file reaches a prototype other than as `Name.prototype.KEY`, so no prototype method is admitted as an owner: analysis stays partial with the `member-assigned function` disclosure and no finding.

## Must Not

- Own the replaced prototype method or credit the test with observing it.
- Report a clean or complete result.

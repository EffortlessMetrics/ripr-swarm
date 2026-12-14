# Fixture: javascript_prototype_method_instance_shadow_partial

Spec: RIPR-SPEC-0243

## Given

The `Negotiator` constructor writes `this.first = function () {...}`, so every instance shadows `Negotiator.prototype.first`. The diff changes the prototype method; the test calls `new Negotiator(['a', 'b']).first()`, which reaches the instance function. The real `node --test` run of the edit passes.

## When

`cargo xtask fixtures javascript_prototype_method_instance_shadow_partial` analyzes the changed line through the real CLI.

## Then

The prototype method is not admitted as an owner (its member is written twice), so analysis stays partial with the `member-assigned function` disclosure and no finding.

## Must Not

- Own the shadowed prototype method or credit the test with observing it.
- Report a clean or complete result.

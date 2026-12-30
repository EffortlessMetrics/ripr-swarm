# Fixture: python_init_default_return_arrow_no_boundary

Spec: RIPR-SPEC-0028
Spec: RIPR-SPEC-0108

## Given

`Lock.__init__(self, *, fast: bool = False) -> None` sets `self.yields = not fast`. The test builds `Lock()` and asserts `lock.yields is True`.

## When

The keyword-only default changes to `True` on the signature line, which also carries the `-> None` return annotation.

## Then

One `exposed` finding with no repair card and no missing discriminator. The signature line compares nothing: the `>` of the `->` arrow is not an operator, so there is no `True == None` boundary to ask a test for. The test does notice the edit: `Lock()` leaves `fast` to its default, `self.yields = not fast` stores `True` before the edit and `False` after it, and `assert lock.yields is True` holds only for the first (`strong_oracle_observes_constructor_store`). pytest passes on the old source and fails on the new one.

Expected class (checked against `expected/check.json` by `check-fixture-contracts`):

```expected-classes
probe:src_kwlib___init__.py:python_preview:5cf6d8a6 -> exposed
```

## Must Not

Emit a repair card or a `missing_discriminator` built from the default literal and the return annotation, or read the finding as anything weaker than `exposed`.

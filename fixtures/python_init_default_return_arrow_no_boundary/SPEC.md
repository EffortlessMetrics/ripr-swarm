# Fixture: python_init_default_return_arrow_no_boundary

Spec: RIPR-SPEC-0028
Spec: RIPR-SPEC-0108

## Given

`Lock.__init__(self, *, fast: bool = False) -> None` sets `self.yields = not fast`. The test builds `Lock()` and asserts `lock.yields is True`.

## When

The keyword-only default changes to `True` on the signature line, which also carries the `-> None` return annotation.

## Then

One `weakly_exposed` finding with no repair card and no missing discriminator. The signature line compares nothing: the `>` of the `->` arrow is not an operator, so there is no `True == None` boundary to ask a test for.

Expected class (checked against `expected/check.json` by `check-fixture-contracts`):

```expected-classes
probe:src_kwlib___init__.py:python_preview:5cf6d8a6 -> weakly_exposed
```

## Must Not

Emit a repair card or a `missing_discriminator` built from the default literal and the return annotation, or raise the finding to `exposed`.

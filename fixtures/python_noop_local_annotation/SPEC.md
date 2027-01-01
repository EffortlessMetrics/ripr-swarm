# Fixture: python_noop_local_annotation

Spec: RIPR-SPEC-0238

## Given

A Python diff changes only the annotation of a local variable of `resolve`
(`env: int | None = None` to `env: str | None = None`). The target name and
the value are the same on both sides, and a test pins `resolve(1) == 1`.

## When

`ripr check` analyzes the diff through the Python preview adapter.

## Then

RIPR emits no behavior probe. Python does not evaluate or store the
annotation of a plain name in a function body, so no test can notice the
edit (#23256).

## Must Not

- Classify the annotation edit `exposed`.
- Drop the finding of a value edit, a renamed target or an attribute target
  on the same line.
- Drop the finding of the same edit in a class body, also one written inside
  a function (`python_local_annotation_class_in_function`).

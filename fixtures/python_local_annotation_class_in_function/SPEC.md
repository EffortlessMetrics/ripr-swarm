# Fixture: python_local_annotation_class_in_function

Spec: RIPR-SPEC-0238

## Given

A Python diff changes the annotation of a field of a class written inside
the function `describe` (`size: int = n` to `size: str = n`). The function
returns the name of that annotation, and a test pins it.

## When

`ripr check` analyzes the diff through the Python preview adapter.

## Then

RIPR keeps the finding. A class body stores its annotations in
`__annotations__`, also when the class sits inside a function, so the edit
changes what `describe` returns.

## Must Not

- Report no finding because the line is indented under a `def` (#23256
  drops only an annotated plain name that is a statement of the function
  body itself).

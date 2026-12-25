# Fixture: python_conditional_class_type_checking

Spec: RIPR-SPEC-0028

## Given

`Deadline` is defined in the `else` arm of `if TYPE_CHECKING:`, with a stub in the
type-checking arm. A test asserts the exact error message of `Deadline.shift`.

## When

The error message changes.

## Then

`Deadline.shift` owns the finding and it reads `exposed`.

## Must Not

Report the edit as a module-level statement.

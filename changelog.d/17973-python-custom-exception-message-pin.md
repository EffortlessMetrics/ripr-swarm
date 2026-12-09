<!-- section: Fixed -->
- Python: a `match=` or `assertRaisesRegex` pattern that fits a sibling raise no longer credits an edited raise message as `exposed` when the exception is a plain class defined in the same file (`class ParseError(ValueError): pass`). The check already applied to builtin exception classes (#17973).

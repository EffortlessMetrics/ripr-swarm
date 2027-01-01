# RIPR-SPEC-0243 addendum: the message of the project's own error class

**Amends rule 4 and the one-line guarded throw (RIPR-SPEC-0027, #20478) for
#23134.** When a one-line edit changes the arguments of `throw new X(..)` and `X`
is a class of the project, ripr reads `X` and works out the message on both
sides. The two messages replace the text of the first argument in every check
of rule 4.

ripr follows `X` in the changed file or through relative imports and named
re-exports, and then each class it extends, down to a built-in error. On that
way it reads

- a class without a constructor, which hands its arguments on;
- `super(..)` with string literals, parameters and their defaults, `+`,
  templates, `??`, `||`, and `toLowerCase()`, `toUpperCase()` or `trim()` of
  ASCII text;
- a field `message = ".."`, a parameter property `message`, and
  `this.message = ..`, where the most derived class has the last word;
- a constructor whose other statements only store values, or call
  `Error.captureStackTrace` or `Object.setPrototypeOf`.

Then

- a check of the message earns no credit when both messages match it alike, as
  with `constructor(id) { super("too low") }`. That holds for a string, for an
  anchored regex and for the object form of `toThrow`, which in a test file
  that imports from `vitest` earns nothing for a followed class whatever the
  messages are (#23033);
- a one-line guarded throw of such a class keeps `exposed` under the conditions
  that hold for a built-in class. The test file must not mock a module, which
  can replace the class. The object form of `toThrow` (Vitest never matches it
  with a thrown `Error`), a pinned class other than `Error`, a pinned
  `name`, and a regex of `node:assert`, which also reads the name, earn nothing.

Anything else leaves the reading as it was: a call or a branch that sets the
message, an accessor or method `message`, a decorator, a rest or destructured
parameter, a class bound twice or written to, `export *`, and a class of a
package.

## Implementation Mapping

- `crates/ripr/src/analysis/language/typescript/error_payload_guard/own_error_message.rs`
  works out the messages; `with_own_error_class` in `error_payload_guard.rs`
  hands them to rule 4, and `witnessed_throws` in `one_line_guard_throw.rs` to
  the one-line form.

## Test Mapping

- `own_error_message/tests.rs` holds the class forms that are followed and those
  that are not.
- `crates/ripr/tests/typescript_inline_guard_throw.rs` checks both spellings of
  the guard.

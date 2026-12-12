# Fixture: typescript_effect_owner_result_derived_values

Spec: RIPR-SPEC-0243

Additional contract: RIPR-SPEC-0108; #17882 (follows #17392).

## Given

An owner appends a string to a module-level log and returns `v + 1`. The
change alters only the appended string. Ten tests each assert the owner's
return value through a value the test itself builds from the owner call: a
copied local, a declaration followed by an assignment, a type assertion, a
namespace call, an array and an object around the call, a destructured
element, an accumulating assignment, arithmetic inside the assertion, and a
local expression-bodied arrow. No test reads the log.

## When

Analyze the committed change in `diff.patch` with the TypeScript adapter.

## Then

The side-effect finding is `weakly_exposed`. Every asserted value comes only
from the owner call, which the change does not touch, exactly as
`expect(day(0)).toBe(1)` would. Found by the over-credit audit of 2026-12-09:
each of these shapes read `exposed` while the real vitest suite passes on
the code before and after the change.

The honesty corpus independently rejects promotion to `exposed`, even if
the golden report is regenerated.

## Must Not

- Read a value the test builds only from the owner's own call as observing
  the owner's side effect.
- Infer a runtime mutation result from static evidence.

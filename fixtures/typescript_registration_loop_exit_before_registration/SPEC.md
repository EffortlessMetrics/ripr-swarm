# Fixture: typescript_registration_loop_exit_before_registration

Spec: RIPR-SPEC-0243

Additional contract: #18939 (Rule 21b).

## Given

`f` returns `a + 2` where it returned `a + 1`. The only test file registers
its tests in a `for...of` loop over a same-file literal table, and each
registered test asserts `expect(f(a)).toBe(b)` with an exact-value matcher.
Every row sets `skip`, and the loop body runs `if (skip) continue;` before
the registering call, so no test is registered.

## When

Analyze the committed change in `diff.patch` with the TypeScript adapter.

## Then

The finding is `static_unknown`, never `exposed`. The loop is reached, and
the registration is reported as conditional, because the literal table no
longer shows that the registering call runs. The honesty corpus independently
rejects promotion to `exposed`, even if the golden report is regenerated.

## Must Not

- Credit an assertion inside a test that the loop may never register.
- Infer a runtime mutation result from static evidence.

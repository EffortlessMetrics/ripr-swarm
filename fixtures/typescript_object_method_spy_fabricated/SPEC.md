# Fixture: typescript_object_method_spy_fabricated

Spec: RIPR-SPEC-0243

Additional contract: RIPR-SPEC-0108; #17990.

## Given

An exported object literal `api` has a method `rate` that returns `20`;
the change makes it return `21`. The only test replaces the method with
`vi.spyOn(api, "rate").mockReturnValue(20)` and then asserts
`expect(api.rate("eu")).toBe(20)`.

## When

Analyze the committed change in `diff.patch` with the TypeScript adapter.

## Then

The finding is `no_static_path` and carries
`typescript_spy_fabricated_observer`: the asserted call runs the fabricated
spy, not the changed method body, so the test is not related to the changed
line (RIPR-SPEC-0243, replaced object-literal method). This is the reading a
fabricated `spyOn` on a class method already has.

Separate executed evidence (vitest 5.1.2, node 22, recorded for #17990): the
test exits 0 before the change and exits 0 after it.

The honesty corpus independently rejects promotion to `exposed`, even if
the golden report is regenerated.

## Must Not

- Credit a call to an object-literal method the test body replaced with a
  fabricated spy.
- Infer a runtime mutation result from static evidence.

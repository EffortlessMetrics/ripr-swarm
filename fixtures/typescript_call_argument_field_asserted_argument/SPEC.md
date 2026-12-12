# Fixture: typescript_call_argument_field_asserted_argument

Spec: RIPR-SPEC-0098

Additional contract: #17554.

## Given

`loadText` passes an options literal to the global `fetch`, and the edit changes the `headers` field of that literal. The test stubs `fetch` with `vi.stubGlobal` and checks the spy with `toHaveBeenCalledWith("/api/a", { headers: { accept: "application/json" } })`, which spells the changed property with its new value.

## When

Analyze the committed change in `diff.patch` with the TypeScript adapter.

## Then

The field finding stays `exposed`: the related test observes the argument the call receives, and the asserted payload names the new value, so the call-argument limitation of `typescript_call_argument_field_stubbed_fetch` does not apply. This is the control for the advice that fixture gives.
The honesty corpus independently requires the promotion, even if the golden report is regenerated.

## Must Not

- Keep the call-argument limitation when a related test asserts the exact argument with the new value.
- Infer a runtime mutation result from static evidence.

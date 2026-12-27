# Fixture: typescript_call_argument_field_stubbed_fetch

Spec: RIPR-SPEC-0098

Additional contract: #17554.

## Given

`loadText` passes an options literal to the global `fetch`, and the edit changes the `headers` field of that literal. The test stubs `fetch` with `vi.stubGlobal`, asserts `expect(await loadText("a")).toBe("hi")`, and checks the spy with `toHaveBeenCalledWith("/api/a", expect.anything())`.

## When

Analyze the committed change in `diff.patch` with the TypeScript adapter.

## Then

The field finding is `weakly_exposed`, never `exposed`: the changed field goes to a call outside the project, not into the owner's return, so the exact assertion on the result passes on both versions while `fetch` is stubbed. The limitation names the argument and suggests asserting what the call receives; `typescript_call_argument_field_asserted_argument` shows that following that advice clears it.
The honesty corpus independently rejects promotion to `exposed`, even if the
golden report is regenerated.

## Must Not

- Credit an exact assertion on the owner's return for a field the owner only passes to an unbound global call.
- Infer a runtime mutation result from static evidence.

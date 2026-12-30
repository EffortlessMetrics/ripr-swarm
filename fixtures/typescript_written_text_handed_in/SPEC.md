# Fixture: typescript_written_text_handed_in

Spec: RIPR-SPEC-0243

Additional contract: #21009.

## Given

The same `serialize` and the same edit (`; Path=` to `; Route=`) as `typescript_written_text_expected`. The only test passes no path and hands the text in as a note: `expect(serialize("a", "b", { note: "; Path=/x" })).toBe("a=b; Path=/x")`. The changed line never runs, so the test passes on both versions.

## When

Analyze the committed change in `diff.patch` with the TypeScript adapter.

## Then

The finding is `weakly_exposed`, never `exposed`: the expected text also stands in the call's arguments, so it does not show that the changed line wrote it.
The honesty corpus independently rejects promotion to `exposed`, even if the
golden report is regenerated.

## Must Not

- Credit replaced text that the test itself supplies.
- Infer a runtime mutation result from static evidence.

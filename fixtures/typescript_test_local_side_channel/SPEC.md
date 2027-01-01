# Fixture: typescript_test_local_side_channel

Spec: RIPR-SPEC-0243

Additional contract: RIPR-SPEC-0108; #20895 (follow-up to #18059).

## Given

`Hooks.hook` records the hook's name in `this.names`, stores the callback and
returns. `run` calls the stored callbacks. The change alters only what is
pushed onto `names`. The only test registers two callbacks that push literals
onto a local `order` array and asserts that array.

## When

Analyze the committed change in `diff.patch` with the TypeScript adapter.

## Then

```expected-classes
probe:src_hooks.ts:typescript_preview:6a9f6257 -> weakly_exposed
```

The side-effect finding is `weakly_exposed`: `order` records whether, in what
order and how often the test's callbacks ran, and nothing reads `names`, so
the changed statement decides none of that.

The honesty corpus independently rejects promotion to `exposed`, even if the
golden report is regenerated.

## Must Not

- Read a local written only by the test's own callbacks as observing an owner
  statement that cannot decide how those callbacks run.
- Infer a runtime mutation result from static evidence.

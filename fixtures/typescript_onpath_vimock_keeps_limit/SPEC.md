# Fixture: typescript_onpath_vimock_keeps_limit

Spec: RIPR-SPEC-0243
Spec: RIPR-SPEC-0108

## Given

The owner `isRemote` in `src/filter.ts` changes `"remote"` to `"hybrid"`.
The owner's module imports `normalize` from `./kinds`. `src/view.test.ts`
reaches the owner through `remoteCount` in `src/view.ts` and mocks
`./kinds`, the owner's own dependency. This is the negative control for
`typescript_offpath_vimock_keeps_reason` (#17574).

## When

```bash
cargo xtask fixtures typescript_onpath_vimock_keeps_limit
```

## Then

The `mocked_module` static limit and its `typescript_mock_only_observer`
limitation stay: the mock replaces a module the owner's code calls, so the
behavior under that test may be the mock's.

## Must Not

The finding must not drop the limit, promote past `static_unknown`, or emit a
repair packet.

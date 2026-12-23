# Fixture: typescript_offpath_vimock_keeps_reason

Spec: RIPR-SPEC-0243
Spec: RIPR-SPEC-0108

## Given

The owner `isRemote` in `src/filter.ts` changes `"remote"` to `"hybrid"`.
`src/filter.test.ts` calls `filterRemote` without mocks. `src/view.test.ts`
reaches the owner through `remoteCount` in `src/view.ts` and mocks
`./store`, a module `view.ts` reads. The owner's module does not import
`store.ts`, and `store.ts` does not import the owner's module (#17574).

## When

```bash
cargo xtask fixtures typescript_offpath_vimock_keeps_reason
```

or:

```bash
ripr check \
  --root fixtures/typescript_offpath_vimock_keeps_reason/input \
  --diff fixtures/typescript_offpath_vimock_keeps_reason/diff.patch
```

## Then

The finding keeps its own reason: `static_unknown` with the
`missing_target_shape` actionability it has without `view.test.ts`. The mock
of `./store` replaces only an input of a caller; the owner's code runs for
real, so it carries no `mocked_module` limit, no
`typescript_mock_only_observer` limitation and no "add mock-shape support"
route.

## Must Not

The finding must not promote past `static_unknown` and must not emit a repair
packet. A mock of a module on the owner's path keeps the limit
(`typescript_onpath_vimock_keeps_limit`).

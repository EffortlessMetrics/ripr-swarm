# Fixture: typescript_async_rejects_tothrow_repair

Spec: RIPR-SPEC-0087

## Given

A TypeScript package has two error-path owners whose thrown error class changes
from `RangeError` to `TypeError`:

- `parseAsync` is an `async` function, so the changed `throw` is observed as a
  promise rejection;
- `parseSync` is synchronous, so the changed `throw` is observed synchronously.

Both related Jest tests use a bare throw matcher. The asynchronous test waits
with `await expect(parseAsync(-1)).rejects.toThrow()`, while the synchronous
control passes a throwing callback to `expect(...).toThrow()`.

The fixture workspace enables the TypeScript preview adapter via `ripr.toml`
and carries the Jest package metadata needed for a complete preview repair
packet.

## When

```bash
cargo xtask fixtures typescript_async_rejects_tothrow_repair
```

or:

```bash
ripr check \
  --root fixtures/typescript_async_rejects_tothrow_repair/input \
  --diff fixtures/typescript_async_rejects_tothrow_repair/diff.patch \
  --mode fast
```

## Then

The TypeScript preview adapter:

- reports one weakly-exposed error-path finding for each owner;
- renders the bare asynchronous oracle as `await expect(...).rejects.toThrow()`;
- projects the asynchronous repair shape as
  `await expect(parseAsync(-1)).rejects.toThrow(TypeError)`;
- keeps the synchronous control shape as
  `expect(() => parseSync(-1)).toThrow(TypeError)`;
- keeps both packets preview advisory only.

## Must Not

- Project the asynchronous rejection as synchronous `expect(...).toThrow(...)`;
  that assertion receives a promise and cannot observe the throw.
- Weaken or remove the synchronous throw control.
- Execute Jest or Vitest, call a provider, generate a test, or treat TypeScript
  preview evidence as gate, badge, baseline, RIPR Zero, or support-tier
  authority.

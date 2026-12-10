# Fixture: typescript_module_value_unused

Spec: RIPR-SPEC-0243

## Given

The same changed exported initializer as `typescript_module_value_use`
(`export const stop = ...`). The test imports `stop` but never references it
in the test body; its only mention is in a comment.

## When

```bash
cargo xtask fixtures typescript_module_value_unused
```

## Then

The unused import (and the comment mention) is not a value use, so the
heuristic `module_value_use` relation does not link the test through it.
The test does call `collect`, an exported function of the same module that
reads `stop` (`value === stop`), so since #18431 the test relates through
`collect` as a closure entry: the finding reads `static_unknown` (reach only
through a value passed between functions), never `exposed` or
`weakly_exposed`.

## Must Not

- Relate a test through an import that the test body never uses.
- Credit the closure relation through `collect` as an exposure.

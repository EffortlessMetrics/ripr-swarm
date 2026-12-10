# Effect static evidence corpus

Spec: RIPR-SPEC-0027

## Given

Versioned TypeScript workspaces with one explicit changed Effect owner and authored test evidence. Each case records the complete before and after source, test source, and expected classification.

## When

The public `ripr check --diff` command analyzes each case without executing project code. The corpus integration test repeats the run through the persisted fact cache.

## Then

A positive case needs the same program execution and a discriminating assertion. Known absence of execution or observation stays an actionable gap. Unsupported semantics or version-sensitive APIs stay unresolved.

## Must Not

Pool execution and assertion evidence across tests, treat an Effect object as its completed result, execute user code, or count runtime-only corpus entries as supported static semantics. Deliberately invalid version and identity controls test refusal and are not runtime validation cases.

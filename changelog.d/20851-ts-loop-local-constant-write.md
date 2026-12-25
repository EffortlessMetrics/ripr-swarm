<!-- section: Fixed -->
- TypeScript/JavaScript: a constant written to a function's local inside a branch of a loop (`finished = true;`) is no longer credited by an exact assertion on the function's result, which can pass on both versions; the credit stays when that write is the only source of the returned value (#20851).

<!-- section: Fixed -->
- JavaScript/TypeScript: an error payload that awaits a bound owner promise through `.then(onFulfilled)` or `.finally(..)` (`await assert.rejects(pending.then(v => v), { message })` with `const pending = parse('text')`) is read as reaching the owner, since those calls keep the rejection; a `.catch(..)` or two-argument `.then` that replaces it still reads weak (#19528).

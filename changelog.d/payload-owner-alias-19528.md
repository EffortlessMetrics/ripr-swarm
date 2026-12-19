<!-- section: Fixed -->
- JavaScript/TypeScript: an error payload that calls the owner through its import alias (`assert.throws(() => parseHeader('text'), ...)` with `parse: parseHeader`) is read as reaching the owner again when another assertion calls `parse` directly, so the finding is no longer demoted to weak (#19528).

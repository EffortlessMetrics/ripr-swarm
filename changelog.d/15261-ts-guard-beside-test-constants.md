<!-- section: Fixed -->
- TypeScript no longer credits a skipped guard arm as `exposed` just because the test file also declares a literal constant (`const EXPECTED = 30;`, an unused `const extra: any = {};`); a constant passed as the argument is still not read as its value (#15261).

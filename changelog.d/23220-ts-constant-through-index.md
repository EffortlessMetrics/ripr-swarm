<!-- section: Fixed -->
- TypeScript: a changed constant is found by the tests that import it through
  an index file (`export { LIMIT } from './keys'`), as a changed function
  already is. ripr said that no test reaches it (#23220).

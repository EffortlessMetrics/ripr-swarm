<!-- section: Fixed -->
- **TypeScript, JavaScript**: a loop over a written list of names, as in `for (const alias of ['equals', 'is']) Schema.prototype[alias] = ..`, takes the tests only from the methods it names, no longer from every method of the file. A descriptor that only sets flags (`{ enumerable: true }`) takes them from none. (#23682)

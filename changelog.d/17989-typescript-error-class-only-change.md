<!-- section: Fixed -->
- TypeScript: when a change swaps only the built-in error class a line throws and keeps the message, a test that checks only the message (`toThrow("text")`, a `toThrow` regex, a message-only object) no longer reads `exposed`; a class check such as `toThrow(RangeError)` still does (#17989).

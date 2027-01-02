<!-- section: Fixed -->
- TypeScript: `Object.assign(new EventEmitter(), makeStore())` in a test file no longer makes ripr say that no test reaches the class methods the file tests. The same holds for a new `Error` or `Map`, an arrow function and `vi.fn()` (#23421)

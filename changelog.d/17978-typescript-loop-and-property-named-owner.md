<!-- section: Fixed -->
- `ripr check` no longer reads `exposed` for a TypeScript or JavaScript change inside a `for (const x of param)` body when every related test call passes an empty array literal, or inside an unmet guard of a function that shares its name with a property it reads, such as `price(item)` returning `item.price` (#17978).

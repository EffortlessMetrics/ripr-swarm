<!-- section: Fixed -->
- TypeScript/JavaScript: an export chain through a compound assignment, such as `exports.price = (exports.cost ||= price)`, now counts `price` as bound to another value. `||=`, `??=` and `+=` yield the slot's existing or combined value rather than `price`, so a test of `exports.price` no longer credits the same-named `function price` (#19408).

<!-- section: Fixed -->
- A Jest test starting with `const { Cart } = require('./cart')` no longer receives credit for a method of `Cart` when the module declares that class and exports it only as `Basket`. The TypeScript preview adapter checks the module's complete export keys and the test's binding before dropping the link (#16493).

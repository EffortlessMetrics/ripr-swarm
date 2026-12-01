<!-- section: Fixed -->
- The TypeScript preview adapter now links a direct Jest boundary check on `new Basket().total(50)` to `Cart.total` when the CommonJS module exports the class as `Basket` and the test destructures that key (#16493).

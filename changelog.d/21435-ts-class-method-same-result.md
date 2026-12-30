<!-- section: Fixed -->
- TypeScript: a class method, getter or constructor no longer reads `exposed` when every tested object gives the same result before and after the change, as `new Order(0).fee()` does for `this.qty * 2` and `this.qty * 3`; the finding names an object that tells them apart (#21435).

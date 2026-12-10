<!-- section: Fixed -->
- TypeScript/JavaScript now credits an AVA `t.like` field assertion only when the test uses AVA's runner and the callback uses its receiver solely for method calls. An unrelated runner, a passed or rebound receiver, and access through `arguments[0]` all withhold exact field credit (#17692).

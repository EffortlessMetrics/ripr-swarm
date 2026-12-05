<!-- section: Fixed -->
- A TypeScript added `|| d` / `?? d` fallback no longer reads `exposed` from a bare `undefined` field value (a test may shadow the global; `void 0` still counts) or from the operand alone when the fallback sits behind a short-circuit guard (`a && (b || 'd')`); both read `weakly_exposed` (#16136).

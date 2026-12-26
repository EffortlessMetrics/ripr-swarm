<!-- section: Fixed -->
- TypeScript preview now suggests an input that changes the result of an added numeric return guard. For example, a new `v < 0` guard before `return v * 2` can be checked at -1. A check at zero skips the guard (#21930).

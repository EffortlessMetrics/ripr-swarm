<!-- section: Fixed -->
- A TypeScript owner in a dotted module such as `price.rules.ts`, imported as `../src/price.rules`, now gets the direct-comparison infection and propagation witness. A same-stem `price.rules.js` sibling or a `price.rules/` directory still leaves the stages unknown (#19511).

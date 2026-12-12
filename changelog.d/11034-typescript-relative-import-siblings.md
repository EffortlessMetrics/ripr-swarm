<!-- section: Fixed -->
- TypeScript and JavaScript analysis now checks which source file a relative
  import can reach. A test importing an adjacent `price.js` could previously
  get credit for catching a change to `price.ts` even though it still passed.
  An emitted `.js` import can still reach the sole TypeScript source (#11034).

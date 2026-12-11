import { Effect } from "effect"
export const resource = Effect.acquireRelease(Effect.succeed(42), () => Effect.void)

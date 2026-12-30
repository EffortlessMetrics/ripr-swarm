import { Effect, Ref } from "effect"
export const acquire = (closed: Ref.Ref<number>) => Effect.acquireRelease(
  Effect.succeed("resource"),
  () => Ref.update(closed, count => count + 1)
)

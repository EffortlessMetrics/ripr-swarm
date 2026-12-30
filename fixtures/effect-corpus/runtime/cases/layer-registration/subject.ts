import { Effect, Layer } from "effect"
import { Threshold } from "@effect-corpus/version"
export const live = Layer.succeed(Threshold, { limit: 10 })
export const accept = (value: number) => Effect.gen(function* () {
  const service = yield* Threshold
  return value <= service.limit
})

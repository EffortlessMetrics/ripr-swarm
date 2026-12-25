import { Context, Effect, Schema } from "effect"

export { TestClock } from "effect/testing"
export const forkChild = Effect.forkChild
export const recover = Effect.catch
export const recoverCause = Effect.catchCause
export const materialize = Effect.result
export class Threshold extends Context.Service<Threshold, { readonly limit: number }>()("corpus/Threshold") {}
export const decodeAtLeast = (minimum: number) =>
  Schema.decodeUnknownEffect(Schema.Number.check(Schema.isGreaterThanOrEqualTo(minimum)))

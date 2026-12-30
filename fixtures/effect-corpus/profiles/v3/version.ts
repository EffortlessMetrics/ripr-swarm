import { Context, Effect, Schema } from "effect"

export { TestClock } from "effect"
export const forkChild = Effect.fork
export const recover = Effect.catchAll
export const recoverCause = Effect.catchAllCause
export const materialize = Effect.either
export class Threshold extends Context.Tag("corpus/Threshold")<Threshold, { readonly limit: number }>() {}
export const decodeAtLeast = (minimum: number) =>
  Schema.decodeUnknown(Schema.Number.pipe(Schema.greaterThanOrEqualTo(minimum)))

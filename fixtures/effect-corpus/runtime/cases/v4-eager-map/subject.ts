import { Effect } from "effect"
export const construct = (values: number[]) => Effect.mapEager(Effect.succeed(1), () => values.push(42))

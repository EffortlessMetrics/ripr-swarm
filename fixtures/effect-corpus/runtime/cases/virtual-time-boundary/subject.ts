import { Effect } from "effect"
export const delayed = Effect.delay(Effect.succeed("ready"), "1 second")

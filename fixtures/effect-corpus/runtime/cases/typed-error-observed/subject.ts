import { Effect } from "effect"
export const request = () => Effect.fail({ _tag: "Denied" as const, code: 403 })

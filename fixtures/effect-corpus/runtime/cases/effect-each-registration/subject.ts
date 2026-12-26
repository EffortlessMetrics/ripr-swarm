import { Effect } from "effect"
export const decide = (value: number) => Effect.sync(() => value >= 10 ? "eligible" : "blocked")

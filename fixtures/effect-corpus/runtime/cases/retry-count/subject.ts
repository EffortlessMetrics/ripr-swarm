import { Effect, Schedule } from "effect"
export const retry = (attempt: Effect.Effect<string, string>) =>
  attempt.pipe(Effect.retry(Schedule.recurs(2)))

import { Effect } from "effect";
export function value() {
  return Effect.succeed(42);
}

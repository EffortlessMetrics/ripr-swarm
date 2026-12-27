import { effect as verify, expect } from "@effect/vitest"
import { Effect } from "effect"
import { decide } from "./subject.js"
verify("an imported registration alias executes the Effect", () =>
  Effect.map(decide(10), value => expect(value).toBe("eligible")))

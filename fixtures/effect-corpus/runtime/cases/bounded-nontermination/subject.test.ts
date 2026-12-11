import { expect, it } from "@effect/vitest"
import { Effect } from "effect"
import { completion } from "./subject.js"
it.effect("a nonterminating mutant is a timeout", () =>
  Effect.map(completion, value => expect(value).toBe("ready")), 100)
